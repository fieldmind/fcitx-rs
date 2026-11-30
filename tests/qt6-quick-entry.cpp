// Qt Quick TextInput exercises the same fcitx-rs QtGui QPA plugin.
#include <QGuiApplication>
#include <QInputMethodEvent>
#include <QQuickItem>
#include <QQuickView>
#include <QTimer>
#include <QUrl>
#include <QWindow>
#include <QElapsedTimer>
#include <cstdio>

class PreeditWatcher final : public QObject {
public:
    bool sawPreedit = false;
    bool cleared = false;
protected:
    bool eventFilter(QObject *, QEvent *event) override {
        if (event->type() == QEvent::InputMethod) {
            auto *input = static_cast<QInputMethodEvent *>(event);
            if (!input->preeditString().isEmpty()) sawPreedit = true;
            else if (sawPreedit) cleared = true;
        }
        return false;
    }
};

int main(int argc, char **argv) {
    QGuiApplication app(argc, argv);
    if (argc != 2) return 2;
    QQuickView view;
    view.setSource(QUrl::fromLocalFile(QString::fromLocal8Bit(argv[1])));
    if (view.status() == QQuickView::Error) return 2;
    view.show();
    QObject *entry = view.rootObject()->findChild<QObject *>(QStringLiteral("entry"));
    if (!entry) return 2;
    PreeditWatcher watcher;
    entry->installEventFilter(&watcher);
    const bool expectRestart = qEnvironmentVariableIsSet("FCITX_QUICK_EXPECT_RESTART");
    const bool expectPassword = qEnvironmentVariableIsSet("FCITX_QUICK_PASSWORD");
    const bool expectDirect = qEnvironmentVariableIsSet("FCITX_QUICK_DIRECT_TEST");
    const bool manualTest = qEnvironmentVariableIsSet("FCITX_MANUAL_TEST");
    const QString expectedText = qEnvironmentVariable("FCITX_EXPECT_QT_TEXT", "是，");
    QElapsedTimer elapsed;
    elapsed.start();
    bool sawPreedit = false;
    bool sawPopup = false;
    QTimer poll;
    QObject::connect(&poll, &QTimer::timeout, entry, [&] {
        sawPreedit |= !entry->property("preeditText").toString().isEmpty();
        for (QWindow *window : QGuiApplication::allWindows()) {
            if (window->isVisible() &&
                window->title() == QStringLiteral("fcitx-rs candidates"))
                sawPopup = true;
        }
        if ((expectPassword || expectDirect) && entry->property("text").toString() ==
                QStringLiteral("safe9")) {
            if (sawPreedit || sawPopup || watcher.sawPreedit) {
                std::fprintf(stderr, "Qt Quick direct input: composition or candidates leaked (property=%d popup=%d event=%d)\n",
                             sawPreedit, sawPopup, watcher.sawPreedit);
                app.exit(1);
            } else {
                std::puts(expectDirect ? "Qt Quick daemon outage: typed safe9 without composition"
                                       : "Qt Quick password: typed safe9 without composition");
                app.exit(0);
            }
        } else if (!expectPassword && !expectDirect &&
                   entry->property("text").toString() == expectedText &&
                   sawPreedit && sawPopup && (!expectRestart || watcher.cleared)) {
            std::printf(expectRestart
                ? "Qt Quick restart: stale preedit cleared; committed %s\n"
                : "Qt Quick TextInput: preedit, popup, committed %s\n",
                expectedText.toUtf8().constData());
            app.exit(0);
        } else if (elapsed.elapsed() > (manualTest ? 60000 : 10000)) {
            std::fprintf(stderr, "Qt Quick TextInput: text='%s', preedit=%d popup=%d cleared=%d\n",
                         entry->property("text").toString().toUtf8().constData(),
                         sawPreedit, sawPopup, watcher.cleared);
            app.exit(1);
        }
    });
    poll.start(25);
    return app.exec();
}
