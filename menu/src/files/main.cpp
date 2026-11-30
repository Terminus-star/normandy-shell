// normandy-files: the files service executable (plan D8). Owns io.github.terminus_star.NormandyFiles on the session bus.
//   normandy-files                  run the service
//   normandy-files --selftest DIR   list DIR (a file:// folder) headless, print the rows as JSON lines
//                                   {"t_ms":..,"items":[{"name","path","icon","thumb"}...]} (the `--headless` shape of
//                                   normandy-desktop), then quit. Needs no compositor and does not touch the bus.
#include "folder.h"

#include <QApplication>
#include <QDBusConnection>
#include <QElapsedTimer>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QTimer>
#include <QUrl>

#include <cstdio>

static int selftest(QApplication &app, const QString &dir)
{
    QElapsedTimer clock;
    clock.start();
    QVariantMap opts{{QStringLiteral("previews"), true}, {QStringLiteral("thumb_px"), 64}, {QStringLiteral("sort_mode"), 0}};
    // never deleted: the lister restarts a timer in its destructor, which throws once the event loop is gone
    auto &view = *new FolderView(QStringLiteral("selftest"), QUrl::fromLocalFile(dir), opts);
    QTimer timeout;
    timeout.setSingleShot(true);
    QObject::connect(&timeout, &QTimer::timeout, &app, [&] { std::fprintf(stderr, "selftest: timeout\n"); app.exit(2); });
    timeout.start(10000);
    // after the listing completed, wait one more coalesce period for thumbnails, then print once and quit
    QObject::connect(&view, &FolderView::completed, &app, [&] {
        std::fprintf(stderr, "selftest: completed, %lld rows\n", qlonglong(view.rows().size()));
        QTimer::singleShot(1500, &app, [&] {
            QJsonArray items;
            for (const QVariantMap &r : view.rows()) {
                QString path = r.value(QStringLiteral("local_url")).toUrl().toLocalFile();
                items.append(QJsonObject{{QStringLiteral("name"), r.value(QStringLiteral("display")).toString()},
                                         {QStringLiteral("path"), path},
                                         {QStringLiteral("icon"), r.value(QStringLiteral("icon")).toString()},
                                         {QStringLiteral("thumb"), r.value(QStringLiteral("thumb")).toString().isEmpty() ? QJsonValue() : QJsonValue(r.value(QStringLiteral("thumb")).toString())}});
            }
            QJsonObject line{{QStringLiteral("t_ms"), double(clock.elapsed())}, {QStringLiteral("items"), items}};
            std::printf("%s\n", QJsonDocument(line).toJson(QJsonDocument::Compact).constData());
            std::fflush(stdout);
            app.exit(0);
        });
    });
    const int rc = app.exec();
    std::fprintf(stderr, "selftest: exec returned %d\n", rc);
    return rc;
}

int main(int argc, char **argv)
{
    const QStringList args = [&] { QStringList a; for (int i = 1; i < argc; ++i) a << QString::fromLocal8Bit(argv[i]); return a; }();
    const bool test = args.value(0) == QLatin1String("--selftest");
    if (test) {
        qputenv("QT_QPA_PLATFORM", "offscreen"); // QPixmap needs a GUI app; no compositor needed
    }
    QApplication app(argc, argv);
    app.setQuitOnLastWindowClosed(false);
    app.setQuitLockEnabled(false); // KIO jobs hold quit locks; the last one finishing would otherwise quit the service
    app.setApplicationName(QStringLiteral("normandy-files"));
    if (test) {
        if (args.size() < 2) {
            std::fprintf(stderr, "usage: normandy-files --selftest DIR\n");
            return 2;
        }
        return selftest(app, args.at(1));
    }

    QDBusConnection bus = QDBusConnection::sessionBus();
    if (!bus.registerService(QStringLiteral("io.github.terminus_star.NormandyFiles"))) {
        std::fprintf(stderr, "normandy-files: io.github.terminus_star.NormandyFiles is already taken, another instance runs. Exiting.\n");
        return 0;
    }
    FilesService service;
    bus.registerObject(QStringLiteral("/io/github/terminus_star/NormandyFiles"), &service, QDBusConnection::ExportAllSlots | QDBusConnection::ExportAllSignals);
    std::fprintf(stderr, "[files] ready on io.github.terminus_star.NormandyFiles\n");
    return app.exec();
}
