// Two Qt Widgets fields verify focus transfer while composition is open.
#include <QApplication>
#include <QElapsedTimer>
#include <QHBoxLayout>
#include <QInputMethodEvent>
#include <QLineEdit>
#include <QTimer>
#include <QWidget>
#include <cstdio>

class TrackedEdit final : public QLineEdit {
public:
    bool sawPreedit = false;
protected:
    void inputMethodEvent(QInputMethodEvent *event) override {
        sawPreedit |= !event->preeditString().isEmpty();
        QLineEdit::inputMethodEvent(event);
    }
};

int main(int argc, char **argv) {
    QApplication app(argc, argv);
    QWidget window;
    QHBoxLayout layout(&window);
    TrackedEdit first;
    QLineEdit second;
    first.setObjectName(QStringLiteral("first"));
    second.setObjectName(QStringLiteral("second"));
    layout.addWidget(&first);
    layout.addWidget(&second);
    window.resize(600, 80);
    window.show();
    QTimer::singleShot(100, &first, [&first] { first.setFocus(); });
    QElapsedTimer elapsed;
    elapsed.start();
    const bool cancelOnFocus = qEnvironmentVariableIsSet("FCITX_EXPECT_CANCEL_ON_FOCUS");
    QTimer poll;
    QObject::connect(&poll, &QTimer::timeout, &window, [&] {
        if (first.sawPreedit &&
            first.text() == (cancelOnFocus ? QString() : QStringLiteral("是")) &&
            second.text() == QStringLiteral("是，")) {
            std::puts(cancelOnFocus
                ? "Qt Wayland focus: old composition canceled; second field committed 是，"
                : "Qt Wayland focus: separate fields committed 是 / 是，");
            app.exit(0);
        } else if (elapsed.elapsed() > 8000) {
            std::fprintf(stderr, "Qt Wayland focus: got '%s' / '%s'\n",
                         first.text().toUtf8().constData(),
                         second.text().toUtf8().constData());
            app.exit(1);
        }
    });
    poll.start(25);
    return app.exec();
}
