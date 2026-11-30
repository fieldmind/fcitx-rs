// Qt's input-context plugin ABI is private. Keep this shim small and compile
// it against the exact Qt 6 private development headers used at deployment.
#include "fcitx_bridge.h"

#include <QCoreApplication>
#include <QDir>
#include <QFileInfo>
#include <QGuiApplication>
#include <QImage>
#include <QInputMethodEvent>
#include <QKeyEvent>
#include <QMouseEvent>
#include <QPaintEvent>
#include <QPainter>
#include <QPointer>
#include <QRasterWindow>
#include <QSettings>
#include <QScreen>
#include <QSurfaceFormat>
#include <QTimer>
#include <QVector>
#include <QWheelEvent>
#include <QWindow>
#include <QtGui/qpa/qplatforminputcontext.h>
#include <QtGui/qpa/qplatforminputcontextplugin_p.h>
#include <functional>
#include <utility>

class CandidateWindow final : public QRasterWindow {
public:
    using Select = std::function<void(size_t, const QByteArray &, const QByteArray &, size_t)>;
    using Page = std::function<void(bool, const QByteArray &, size_t)>;
    CandidateWindow(Select select, Page page)
        : select_(std::move(select)), page_(std::move(page)) {
        QSurfaceFormat format;
        format.setAlphaBufferSize(8);
        setFormat(format);
        setFlags(Qt::ToolTip | Qt::FramelessWindowHint |
                 Qt::WindowDoesNotAcceptFocus);
        setTitle(QStringLiteral("fcitx-rs candidates"));
    }

    bool setPanel(const char *engine, const char *input,
                  const char *const *candidates, size_t count,
                  size_t page, size_t pages, size_t selectedSlot, int verticalCandidates,
                  int theme, int fontSize) {
        const int scale = qBound(1, qRound(devicePixelRatio()), 8);
        FcitxPanelImage *rendered = fcitx_qt6_panel_render(
            engine, input, candidates, count, page, pages, selectedSlot, verticalCandidates,
            theme, fontSize, scale);
        if (!rendered) return false;
        QVector<QRectF> regions;
        for (size_t slot = 0; slot < count; ++slot) {
            int x = 0, y = 0, width = 0, height = 0;
            if (!fcitx_qt6_panel_candidate_region(rendered, slot, &x, &y,
                                                   &width, &height)) break;
            regions.append(QRectF(qreal(x) / scale, qreal(y) / scale,
                                  qreal(width) / scale, qreal(height) / scale));
        }
        QImage image(fcitx_qt6_panel_pixels(rendered),
                     fcitx_qt6_panel_width(rendered),
                     fcitx_qt6_panel_height(rendered),
                     fcitx_qt6_panel_stride(rendered),
                     QImage::Format_ARGB32_Premultiplied);
        image_ = image.copy();
        fcitx_qt6_panel_free(rendered);
        if (image_.isNull()) return false;
        input_ = QByteArray(input);
        labels_.clear();
        for (size_t slot = 0; slot < count && slot < size_t(regions.size()); ++slot)
            labels_.append(QByteArray(candidates[slot]));
        regions_ = std::move(regions);
        pageIndex_ = page;
        image_.setDevicePixelRatio(scale);
        resize(image_.width() / scale, image_.height() / scale);
        if (isVisible()) update();
        return true;
    }

protected:
    void paintEvent(QPaintEvent *) override {
        QPainter painter(this);
        painter.setCompositionMode(QPainter::CompositionMode_Source);
        painter.fillRect(0, 0, width(), height(), Qt::transparent);
        painter.drawImage(QPoint(), image_);
    }
    void mouseDoubleClickEvent(QMouseEvent *event) override {
        if (event->button() != Qt::LeftButton) return;
        for (int slot = 0; slot < regions_.size() && slot < labels_.size(); ++slot) {
            if (!regions_[slot].contains(event->position())) continue;
            const QByteArray input = input_;
            const QByteArray text = labels_[slot];
            select_(size_t(slot), input, text, pageIndex_);
            event->accept();
            return;
        }
    }
    void wheelEvent(QWheelEvent *event) override {
        if (regions_.isEmpty()) return;
        const int delta = event->angleDelta().y();
        if (delta == 0) return;
        const QByteArray input = input_;
        page_(delta < 0, input, pageIndex_);
        event->accept();
    }

private:
    QImage image_;
    QByteArray input_;
    QVector<QByteArray> labels_;
    QVector<QRectF> regions_;
    size_t pageIndex_ = 0;
    Select select_;
    Page page_;
};

class FcitxContext final : public QPlatformInputContext {
public:
    ~FcitxContext() override {
        delete panel_;
        fcitx_qt6_free(client_);
    }
    bool isValid() const override { return true; }
    bool hasCapability(Capability capability) const override {
        return capability != HiddenTextCapability;
    }

    void setFocusObject(QObject *object) override {
        if (focus_ == object) return;
        if (focus_ && client_) call(2);
        hide();
        focus_ = object;
        if (!focus_) return;
        const bool current = client_ && fcitx_qt6_is_current(client_);
        ensureClient();
        if (current && client_) {
            call(1);
            if (!reportOutputHeight()) disconnect();
            update(Qt::ImSurroundingText | Qt::ImCursorPosition | Qt::ImCursorRectangle);
        }
    }

    bool filterEvent(const QEvent *event) override {
        if (!focus_) return false;
        if (event->type() == QEvent::KeyRelease) {
            auto *release = static_cast<const QKeyEvent *>(event);
            if (release->key() == Qt::Key_Shift && client_)
                call(7, 0xffe1, 0);
            return false;
        }
        if (event->type() != QEvent::KeyPress) return false;
        auto *key = static_cast<const QKeyEvent *>(event);
        const auto hints = QPlatformInputContext::queryFocusObject(
            Qt::ImHints, QPointF()).value<Qt::InputMethodHints>();
        if (hints & (Qt::ImhHiddenText | Qt::ImhSensitiveData)) return false;
        ensureClient();
        if (!client_) return false;
        if (!reportOutputHeight()) {
            disconnect();
            return false;
        }
        const QString text = key->text();
        const QByteArray utf8 = text.toUtf8();
        uint32_t modifiers = 0;
        if (key->modifiers() & Qt::ShiftModifier) modifiers |= 1;
        if (key->modifiers() & Qt::ControlModifier) modifiers |= 4;
        if (key->modifiers() & Qt::AltModifier) modifiers |= 8;
        if (key->modifiers() & Qt::MetaModifier) modifiers |= 64;
        const uint32_t sym = key->key() == Qt::Key_Shift ? 0xffe1 :
            (key->nativeVirtualKey()
                ? key->nativeVirtualKey() : static_cast<uint32_t>(key->key()));
        const int result = call(3, sym, modifiers, utf8.constData());
        if (result < 0) {
            disconnect();
            return false;
        }
        return result == 1;
    }

    void update(Qt::InputMethodQueries queries) override {
        if (!focus_ || !client_) return;
        if (queries & (Qt::ImSurroundingText | Qt::ImCursorPosition)) {
            const QString text = QPlatformInputContext::queryFocusObject(
                Qt::ImSurroundingText, QPointF()).toString();
            const int cursor = QPlatformInputContext::queryFocusObject(
                Qt::ImCursorPosition, QPointF()).toInt();
            const QByteArray before = text.left(qBound(0, cursor, text.size())).toUtf8();
            const QByteArray utf8 = text.toUtf8();
            if (call(4, 0, 0, utf8.constData(), before.size()) < 0) disconnect();
        }
        if (client_ && queries & Qt::ImCursorRectangle) {
            const QRectF rect = QPlatformInputContext::cursorRectangle();
            caret_ = rect.toAlignedRect();
            if (call(5, 0, 0, nullptr, 0, caret_.x(), caret_.y(),
                     caret_.width(), caret_.height()) < 0) disconnect();
            if (panel_ && panel_->isVisible()) positionPanel();
        }
    }

    void reset() override {
        if (client_) call(6);
        hide();
    }
    void commit() override {
        if (client_) call(2);
        if (focus_ && client_) call(1);
        hide();
    }

private:
    static void onCommit(void *self, const char *utf8) {
        auto *context = static_cast<FcitxContext *>(self);
        if (!context->focus_) return;
        QInputMethodEvent event;
        event.setCommitString(QString::fromUtf8(utf8));
        QCoreApplication::sendEvent(context->focus_, &event);
    }
    static void onUpdate(void *self, const char *preedit, const char *input,
                         const char *const *candidates, size_t count,
                         const char *engine, size_t page, size_t pages,
                         size_t selectedSlot, size_t cursorByte, int verticalCandidates,
                         int theme, int fontSize) {
        auto *context = static_cast<FcitxContext *>(self);
        if (!context->focus_) return;
        ++context->noticeGeneration_;
        const QString value = QString::fromUtf8(preedit);
        const QByteArray bytes(preedit);
        const int cursor = QString::fromUtf8(bytes.left(static_cast<int>(cursorByte))).size();
        QList<QInputMethodEvent::Attribute> attributes;
        attributes.append({QInputMethodEvent::Cursor, cursor, 1, QVariant()});
        QInputMethodEvent event(value, attributes);
        QCoreApplication::sendEvent(context->focus_, &event);
        if (count == 0) {
            context->hide();
            return;
        }
        context->show(engine, input, candidates, count, page, pages, selectedSlot,
                      verticalCandidates, theme, fontSize);
        if (pages == 0) {
            const auto generation = context->noticeGeneration_;
            QTimer::singleShot(900, context, [context, generation] {
                if (context->noticeGeneration_ == generation) context->hide();
            });
        }
    }
    static void onHide(void *self) {
        auto *context = static_cast<FcitxContext *>(self);
        if (context->focus_) {
            QInputMethodEvent event;
            QCoreApplication::sendEvent(context->focus_, &event);
        }
        context->hide();
    }

    void ensureClient() {
        if (client_ && fcitx_qt6_is_current(client_)) return;
        disconnect();
        client_ = fcitx_qt6_new();
        if (!client_) return;
        const QByteArray appId = QCoreApplication::applicationName().toUtf8();
        if (call(0, 0, 0, appId.constData()) < 0 ||
            (focus_ && call(1) < 0)) {
            disconnect();
            return;
        }
        if (focus_) update(Qt::ImSurroundingText | Qt::ImCursorPosition | Qt::ImCursorRectangle);
        if (focus_ && !reportOutputHeight()) disconnect();
    }
    void disconnect() {
        fcitx_qt6_free(client_);
        client_ = nullptr;
        outputHeight_ = 0;
        onHide(this);
    }
    bool reportOutputHeight() {
        if (!focus_ || !client_) return true;
        QWindow *window = QGuiApplication::focusWindow();
        QScreen *screen = window ? window->screen() : QGuiApplication::primaryScreen();
        const int height = screen ? screen->availableGeometry().height() : 0;
        if (height <= 0 || height == outputHeight_) return true;
        if (call(11, 0, 0, nullptr, 0, 0, height) < 0) return false;
        outputHeight_ = height;
        return true;
    }
    int call(int op, uint32_t key = 0, uint32_t mods = 0,
             const char *text = nullptr, size_t cursor = 0,
             int x = 0, int y = 0, int width = 0, int height = 0,
             const char *candidateText = nullptr) {
        static const FcitxCallbacks callbacks = {onCommit, onUpdate, onHide};
        return fcitx_qt6_request(client_, op, key, mods, text, candidateText, cursor,
                                 x, y, width, height, &callbacks, this);
    }
    bool pointerAllowed() const {
        if (!focus_ || !client_) return false;
        const auto hints = QPlatformInputContext::queryFocusObject(
            Qt::ImHints, QPointF()).value<Qt::InputMethodHints>();
        return !(hints & (Qt::ImhHiddenText | Qt::ImhSensitiveData));
    }
    void show(const char *engine, const char *input,
              const char *const *candidates, size_t count,
              size_t page, size_t pages, size_t selectedSlot, int verticalCandidates,
              int theme, int fontSize) {
        QWindow *focusWindow = QGuiApplication::focusWindow();
        if (!focusWindow) return;
        if (!panel_) panel_ = new CandidateWindow(
            [this](size_t slot, const QByteArray &snapshot, const QByteArray &text,
                   size_t pageIndex) {
                if (!pointerAllowed()) return;
                if (call(8, uint32_t(slot), 0, snapshot.constData(), pageIndex,
                         0, 0, 0, 0, text.constData()) < 0) disconnect();
            },
            [this](bool forward, const QByteArray &snapshot, size_t pageIndex) {
                if (!pointerAllowed()) return;
                if (call(9, 0, forward, snapshot.constData(), pageIndex) < 0) disconnect();
            });
        panel_->setTransientParent(focusWindow);
        if (!panel_->setPanel(engine, input, candidates, count, page, pages, selectedSlot,
                              verticalCandidates, theme, fontSize)) {
            panel_->hide();
            return;
        }
        positionPanel();
        panel_->show();
        if (!refreshTimer_) {
            refreshTimer_ = new QTimer(this);
            refreshTimer_->setInterval(150);
            connect(refreshTimer_, &QTimer::timeout, this, [this] {
                if (!panel_ || !panel_->isVisible() || !pointerAllowed()) {
                    refreshTimer_->stop();
                    return;
                }
                if (!fcitx_qt6_is_current(client_) || !reportOutputHeight() ||
                    call(10) < 0)
                    disconnect();
            });
        }
        refreshTimer_->start();
    }
    void positionPanel() {
        QWindow *focusWindow = QGuiApplication::focusWindow();
        if (focusWindow && panel_)
            panel_->setPosition(focusWindow->mapToGlobal(caret_.bottomLeft()));
    }
    void hide() {
        ++noticeGeneration_;
        if (panel_) panel_->hide();
        if (refreshTimer_) refreshTimer_->stop();
    }

    FcitxClient *client_ = nullptr;
    QPointer<QObject> focus_;
    CandidateWindow *panel_ = nullptr;
    QTimer *refreshTimer_ = nullptr;
    quint64 noticeGeneration_ = 0;
    int outputHeight_ = 0;
    QRect caret_;
};

class FcitxPlugin final : public QPlatformInputContextPlugin {
    Q_OBJECT
    Q_PLUGIN_METADATA(IID "org.qt-project.Qt.QPlatformInputContextFactoryInterface.5.1" FILE "fcitx.json")
public:
    QPlatformInputContext *create(const QString &key, const QStringList &) override {
        if (key.compare(QLatin1String("fcitx-rs"), Qt::CaseInsensitive) != 0) return nullptr;
        // QPlatformInputContext is a Qt private ABI. Do not use a shim built
        // against another Qt release after an application or system update.
        if (QString::fromLatin1(qVersion()) != QLatin1String(QT_VERSION_STR))
            return nullptr;
        const QStringList desktops = qEnvironmentVariable("XDG_CURRENT_DESKTOP").split(':');
        if (desktops.contains(QLatin1String("KDE"), Qt::CaseInsensitive) &&
            QGuiApplication::platformName().startsWith(QLatin1String("wayland"))) {
            QString configHome = qEnvironmentVariable("XDG_CONFIG_HOME");
            if (configHome.isEmpty()) configHome = QDir::homePath() + QLatin1String("/.config");
            QSettings kwin(configHome + QLatin1String("/kwinrc"), QSettings::IniFormat);
            QString selected = kwin.value(QLatin1String("Wayland/InputMethod")).toString();
            if (selected.isEmpty())
                selected = kwin.value(QLatin1String("Wayland/InputMethod[$e]")).toString();
            if (selected.startsWith(QLatin1String("~/")))
                selected.replace(0, 1, QDir::homePath());
            else if (selected.startsWith(QLatin1String("$HOME/")))
                selected.replace(0, 5, QDir::homePath());
            else if (selected.startsWith(QLatin1String("${HOME}/")))
                selected.replace(0, 7, QDir::homePath());
            if (!selected.isEmpty() && QFileInfo::exists(selected))
                return nullptr; // Qt tries the next entry in QT_IM_MODULES: Wayland.
        }
        return new FcitxContext;
    }
};

#include "plugin.moc"
