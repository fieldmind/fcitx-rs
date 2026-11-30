// A Qt text field survives its fcitx-rs daemon restarting mid-composition.
#include <QApplication>
#include <QElapsedTimer>
#include <QInputMethodEvent>
#include <QLineEdit>
#include <QTimer>
#include <cstdio>

class RestartEntry final : public QLineEdit {
public:
    bool sawPreedit = false;
    bool clearedPreedit = false;
    bool clearedBeforeNextPreedit = false;
protected:
    void inputMethodEvent(QInputMethodEvent *event) override {
        if (!event->preeditString().isEmpty()) {
            if (clearedPreedit) clearedBeforeNextPreedit = true;
            sawPreedit = true;
        } else if (sawPreedit) {
            clearedPreedit = true;
        }
        QLineEdit::inputMethodEvent(event);
    }
};

int main(int argc, char **argv) {
    QApplication app(argc, argv);
    RestartEntry entry;
    entry.resize(360, 48);
    entry.show();
    QTimer::singleShot(100, &entry, [&entry] { entry.setFocus(); });
    QElapsedTimer elapsed;
    elapsed.start();
    QTimer poll;
    QObject::connect(&poll, &QTimer::timeout, &entry, [&] {
        if (entry.text() == QStringLiteral("是，") && entry.clearedBeforeNextPreedit) {
            std::puts("Qt Wayland restart: stale preedit cleared; committed 是，");
            app.exit(0);
        } else if (elapsed.elapsed() > 10000) {
            std::fprintf(stderr, "Qt Wayland restart: got '%s', preedit=%d, cleared=%d, next=%d\n",
                         entry.text().toUtf8().constData(), entry.sawPreedit,
                         entry.clearedPreedit, entry.clearedBeforeNextPreedit);
            app.exit(1);
        }
    });
    poll.start(25);
    return app.exec();
}
