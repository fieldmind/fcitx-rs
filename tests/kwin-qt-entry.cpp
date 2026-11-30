// Qt Wayland text-field acceptance client for isolated KWin.
#include <QApplication>
#include <QElapsedTimer>
#include <QLineEdit>
#include <QInputMethodEvent>
#include <QTimer>
#include <QWidget>
#include <QWindow>
#include <cstdio>
#include <cstdlib>

class CheckedEntry final : public QLineEdit {
public:
    bool sawPreedit = false;
protected:
    void inputMethodEvent(QInputMethodEvent *event) override {
        if (!event->preeditString().isEmpty()) sawPreedit = true;
        QLineEdit::inputMethodEvent(event);
    }
};

int main(int argc, char **argv) {
    QApplication app(argc, argv);
    CheckedEntry entry;
    const bool passwordTest = std::getenv("FCITX_QT_PASSWORD_TEST") != nullptr;
    const bool directTest = std::getenv("FCITX_QT_DIRECT_TEST") != nullptr;
    if (passwordTest) {
        entry.setEchoMode(QLineEdit::Password);
        entry.setInputMethodHints(Qt::ImhHiddenText | Qt::ImhSensitiveData);
    }
    entry.setWindowTitle(QStringLiteral("fcitx-rs Qt Wayland proof"));
    entry.resize(360, 48);
    entry.show();
    QTimer::singleShot(100, &entry, [&entry] { entry.setFocus(); });
    QElapsedTimer elapsed;
    elapsed.start();
    const bool expectPopup = std::getenv("FCITX_EXPECT_QT_POPUP") != nullptr;
    const bool manualTest = std::getenv("FCITX_MANUAL_TEST") != nullptr;
    const char *expectedText = std::getenv("FCITX_EXPECT_QT_TEXT");
    const QString expected = QString::fromUtf8(expectedText ? expectedText : "是，");
    bool sawPopup = false;
    QTimer poll;
    QObject::connect(&poll, &QTimer::timeout, &entry, [&] {
        for (QWindow *window : QGuiApplication::allWindows()) {
            if (window->isVisible() && window->title() ==
                    QStringLiteral("fcitx-rs candidates"))
                sawPopup = true;
        }
        if (entry.text() == expected && ((passwordTest || directTest) ? !entry.sawPreedit : entry.sawPreedit) &&
            (!expectPopup || sawPopup)) {
            std::printf("Qt Wayland Entry: committed %s\n", expected.toUtf8().constData());
            app.exit(0);
        } else if (elapsed.elapsed() > (manualTest ? 60000 : 8000)) {
            std::fprintf(stderr, "Qt Wayland Entry: got '%s', preedit=%d, popup=%d\n",
                         entry.text().toUtf8().constData(), entry.sawPreedit, sawPopup);
            app.exit(1);
        }
    });
    poll.start(25);
    return app.exec();
}
