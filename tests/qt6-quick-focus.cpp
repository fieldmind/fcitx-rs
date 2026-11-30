// Open composition must commit to the old Qt Quick field on focus transfer.
#include <QElapsedTimer>
#include <QGuiApplication>
#include <QQuickItem>
#include <QQuickView>
#include <QTimer>
#include <QUrl>
#include <cstdio>

int main(int argc, char **argv) {
    QGuiApplication app(argc, argv);
    if (argc != 2) return 2;
    QQuickView view;
    view.setSource(QUrl::fromLocalFile(QString::fromLocal8Bit(argv[1])));
    if (view.status() == QQuickView::Error) return 2;
    view.show();
    QObject *first = view.rootObject()->findChild<QObject *>(QStringLiteral("first"));
    QObject *second = view.rootObject()->findChild<QObject *>(QStringLiteral("second"));
    if (!first || !second) return 2;
    QElapsedTimer elapsed;
    elapsed.start();
    bool secondPreedit = false;
    QTimer poll;
    QObject::connect(&poll, &QTimer::timeout, second, [&] {
        secondPreedit |= !second->property("preeditText").toString().isEmpty();
        if (first->property("text").toString() == QStringLiteral("是") &&
            second->property("text").toString() == QStringLiteral("是，") &&
            secondPreedit) {
            std::puts("Qt Quick focus: separate fields committed 是 / 是，");
            app.exit(0);
        } else if (elapsed.elapsed() > 10000) {
            std::fprintf(stderr, "Qt Quick focus: got '%s' / '%s', second preedit=%d\n",
                         first->property("text").toString().toUtf8().constData(),
                         second->property("text").toString().toUtf8().constData(),
                         secondPreedit);
            app.exit(1);
        }
    });
    poll.start(25);
    return app.exec();
}
