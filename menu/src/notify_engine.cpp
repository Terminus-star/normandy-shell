// See notify_engine.h. The mapping of every D-Bus member to the library call it makes is in docs/plan-notify-engine.md
// (section 1). Lines printed as "[notify] tested: ..." are what the library answered when the plan's open questions were
// tried on a private bus (scratch/notify-e1/smoke.sh).
#include "notify_engine.h"

#include <QDBusArgument>
#include <QDBusConnection>
#include <QDBusConnectionInterface>
#include <QDBusMetaType>
#include <QDateTime>
#include <QDesktopServices>
#include <QGuiApplication>
#include <QPixmap>
#include <QUrl>

#include <algorithm>
#include <climits>
#include <cstdio>

#include <job.h>
#include <notifications.h>
#include <server.h>
#include <settings.h>

using NM = NotificationManager::Notifications;

namespace
{
constexpr uint kJobFlag = 0x80000000u;
// The library gives the notifications of the portal backend (Flatpak apps) ids with the top bit set, which is our job range
// (and a job's own id could equal one). They get a range of their own in this interface; `libraryId` maps back for the library.
constexpr uint kPortalBase = 0x20000000u;
constexpr uint kPortalMask = 0x1fffffffu;

uint engineId(uint raw)
{
    return (raw & kJobFlag) ? (kPortalBase | (raw & kPortalMask)) : raw;
}

uint libraryId(uint id)
{
    return (id & ~kPortalMask) == kPortalBase ? (kJobFlag | (id & kPortalMask)) : id;
}
const QString kName = QStringLiteral("io.github.terminus_star.NormandyNotifications");
const QString kPath = QStringLiteral("/io/github/terminus_star/NormandyNotifications");
const QString kErrorPrefix = QStringLiteral("io.github.terminus_star.NormandyNotifications.Error.");

void log(const char *fmt, qulonglong a)
{
    std::fprintf(stderr, fmt, a);
    std::fputc('\n', stderr);
}

QStringList urlsOf(const QVariant &v)
{
    QStringList out;
    if (v.canConvert<QVariantList>())
        for (const QVariant &e : v.value<QVariantList>())
            out << e.toUrl().toString();
    return out;
}

// The library's BodyRole is the sanitised markup wrapped as an XML document ("<?xml version="1.0"?><html>...</html>\n");
// Plasma's QML takes it as is. The interface promises the markup itself (b, i, u, a, img, br), so the wrapper goes.
QString bodyMarkup(QString body)
{
    const QString head = QStringLiteral("<?xml version=\"1.0\"?><html>");
    if (!body.startsWith(head))
        return body;
    body.remove(0, head.size());
    body = body.trimmed();
    if (body.endsWith(QLatin1String("</html>")))
        body.chop(7);
    return body;
}

QImage imageOf(const QVariant &v)
{
    if (v.typeId() == QMetaType::QImage)
        return v.value<QImage>();
    if (v.typeId() == QMetaType::QPixmap)
        return v.value<QPixmap>().toImage();
    return QImage();
}

qulonglong ms(const QDateTime &t)
{
    return t.isValid() ? static_cast<qulonglong>(t.toMSecsSinceEpoch()) : 0;
}
} // namespace

QDBusArgument &operator<<(QDBusArgument &arg, const NotifyAction &a)
{
    arg.beginStructure();
    arg << a.key << a.label;
    arg.endStructure();
    return arg;
}
const QDBusArgument &operator>>(const QDBusArgument &arg, NotifyAction &a)
{
    arg.beginStructure();
    arg >> a.key >> a.label;
    arg.endStructure();
    return arg;
}
QDBusArgument &operator<<(QDBusArgument &arg, const NotifyPanel &p)
{
    arg.beginStructure();
    arg << p.output << p.width;
    arg.endStructure();
    return arg;
}
const QDBusArgument &operator>>(const QDBusArgument &arg, NotifyPanel &p)
{
    arg.beginStructure();
    arg >> p.output >> p.width;
    arg.endStructure();
    return arg;
}
QDBusArgument &operator<<(QDBusArgument &arg, const NotifyJobProgress &p)
{
    arg.beginStructure();
    arg << p.count << p.percent;
    arg.endStructure();
    return arg;
}
const QDBusArgument &operator>>(const QDBusArgument &arg, NotifyJobProgress &p)
{
    arg.beginStructure();
    arg >> p.count >> p.percent;
    arg.endStructure();
    return arg;
}

NotifyEngine::NotifyEngine(QObject *parent)
    : QObject(parent)
{
    m_flushTimer.setSingleShot(true);
    m_flushTimer.setInterval(0);
    connect(&m_flushTimer, &QTimer::timeout, this, [this] { flush(); });
    m_untilTimer.setSingleShot(true);
    connect(&m_untilTimer, &QTimer::timeout, this, [this] { dndMaybeChanged(); });
}

bool NotifyEngine::start(bool takeover)
{
    QDBusConnection bus = QDBusConnection::sessionBus();
    QDBusConnectionInterface *iface = bus.interface();
    if (!iface) {
        std::fprintf(stderr, "[notify] no session bus: notification engine not started\n");
        return false;
    }
    // The guard: Plasma's own server would compete with plasmashell for org.freedesktop.Notifications.
    if (!takeover && iface->isServiceRegistered(QStringLiteral("org.kde.plasmashell"))) {
        std::fprintf(stderr, "[notify] plasmashell is on this bus and --notify-takeover is not given: notification engine not started\n");
        return false;
    }
    if (!bus.registerService(kName)) {
        std::fprintf(stderr, "[notify] %s is already taken: notification engine not started\n", qPrintable(kName));
        return false;
    }
    // Plasma's libraries test this property to know that they are the one in charge (only on an explicit takeover).
    if (takeover)
        qApp->setProperty("_plasma_dbus_master", true);

    qDBusRegisterMetaType<QList<QVariantMap>>();
    qDBusRegisterMetaType<QList<uint>>();
    qDBusRegisterMetaType<NotifyAction>();
    qDBusRegisterMetaType<QList<NotifyAction>>();
    qDBusRegisterMetaType<NotifyPanel>();
    qDBusRegisterMetaType<NotifyJobProgress>();

    m_settings = new NotificationManager::Settings(this);
    m_settings->setLive(true);

    // Notifications is a QML type: outside QML its two start-up calls are made by hand through the public
    // QQmlParserStatus interface (the class declares them protected), as in notify_spike.cpp.
    auto make = [this](bool history) {
        auto *m = new NM(this);
        auto *status = static_cast<QQmlParserStatus *>(m);
        status->classBegin();
        m->setShowNotifications(true);
        m->setShowJobs(m_settings->jobsInNotifications());
        m->setGroupMode(NM::GroupDisabled);
        m->setLimit(0);
        m->setShowExpired(history);
        m->setShowDismissed(history);
        // The popup model must not show what arrived during DND once DND ends (the summary card tells about it).
        m->setShowAddedDuringInhibition(history);
        m->setIgnoreBlacklistDuringInhibition(history);
        status->componentComplete();
        return m;
    };
    m_live = make(false);
    m_history = make(true);
    applyFilters();
    watchModel(m_live, false);
    watchModel(m_history, true);

    connect(m_history, &NM::lastReadChanged, this, [this] { emit LastReadChanged(lastReadMs()); });
    connect(m_history, &NM::activeJobsCountChanged, this, [this] { emit JobProgressChanged(jobProgress().count, jobProgress().percent); });
    connect(m_history, &NM::jobsPercentageChanged, this, [this] { emit JobProgressChanged(jobProgress().count, jobProgress().percent); });
    // "Missed notifications in Do Not Disturb": the summary card's button.
    connect(m_history, &NM::showNotificationsRequested, this, [this] { emit HistoryToggleRequested(QString()); });

    auto &server = NotificationManager::Server::self();
    connect(&server, &NotificationManager::Server::notificationRemoved, this, [this](uint id, NotificationManager::Server::CloseReason r) mutable {
        // tested: the library also emits this for our own close() (reason 2): what we noted first stays
        id = engineId(id);
        if (!m_reasons.contains(id))
            m_reasons.insert(id, static_cast<uint>(r)); // 3 = revoked: the sender withdrew it
    });
    connect(&server, &NotificationManager::Server::serviceOwnershipLost, this, [] { std::fprintf(stderr, "[notify] lost org.freedesktop.Notifications\n"); });
    connect(&server, &NotificationManager::Server::validChanged, this, [] { std::fprintf(stderr, "[notify] server validity changed\n"); });
    connect(&server, &NotificationManager::Server::inhibitedByApplicationChanged, this, [this] { dndMaybeChanged(); });
    connect(&server, &NotificationManager::Server::inhibitionApplicationsChanged, this, [this] { dndMaybeChanged(); });
    connect(m_settings, &NotificationManager::Settings::settingsChanged, this, [this] {
        applyFilters();
        dndMaybeChanged();
    });
    connect(m_settings, &NotificationManager::Settings::notificationsInhibitedByApplicationChanged, this, [this] { dndMaybeChanged(); });
    connect(m_settings, &NotificationManager::Settings::notificationInhibitionApplicationsChanged, this, [this] { dndMaybeChanged(); });

    // The server owns org.freedesktop.Notifications (and, through the jobs model, the job-view names) from here on.
    const bool ok = server.init();
    std::fprintf(stderr, "[notify] notification server init: %s\n", ok ? "ok" : "FAILED (another server owns org.freedesktop.Notifications)");

    dndMaybeChanged();

    if (!bus.registerObject(kPath, this, QDBusConnection::ExportAllSlots | QDBusConnection::ExportAllSignals | QDBusConnection::ExportAllProperties)) {
        std::fprintf(stderr, "[notify] cannot register %s\n", qPrintable(kPath));
        return false;
    }
    m_started = true;
    std::fprintf(stderr, "[notify] ready on %s\n", qPrintable(kName));
    return true;
}

// ---- ids and indexes ----------------------------------------------------------------------------------------------

bool NotifyEngine::isJob(uint id)
{
    return (id & kJobFlag) != 0;
}

uint NotifyEngine::idAt(const QModelIndex &idx) const
{
    if (idx.data(NM::TypeRole).toInt() == NM::JobType) {
        if (auto *job = idx.data(NM::JobDetailsRole).value<NotificationManager::Job *>())
            return kJobFlag | job->id();
        return kJobFlag | idx.data(NM::IdRole).toUInt();
    }
    return engineId(idx.data(NM::IdRole).toUInt());
}

QModelIndex NotifyEngine::find(NM *model, uint id) const
{
    if (!model)
        return QModelIndex();
    for (int r = 0; r < model->rowCount(); ++r) {
        const QModelIndex idx = model->index(r, 0);
        if (idAt(idx) == id)
            return idx;
    }
    return QModelIndex();
}

NotifyEngine::Found NotifyEngine::findItem(uint id) const
{
    const QModelIndex hi = find(m_history, id);
    if (hi.isValid())
        return {m_history, hi};
    const QModelIndex li = find(m_live, id);
    return {li.isValid() ? m_live : nullptr, li};
}

// ---- items --------------------------------------------------------------------------------------------------------

int NotifyEngine::cardTimeoutMs(const QModelIndex &idx, bool job) const
{
    if (job) {
        // a running job's card stays (with "permanent job popups"); a finished one times out like a notification
        const bool running = idx.data(NM::JobStateRole).toInt() != NM::JobStateStopped;
        return (running && m_settings->permanentJobPopups()) ? -1 : m_settings->popupTimeout();
    }
    if (idx.data(NM::UrgencyRole).toInt() == NM::CriticalUrgency)
        return -1;
    const int timeout = idx.data(NM::TimeoutRole).toInt();
    if (timeout == 0)
        return -1;
    if (timeout > 0)
        return timeout;
    // -1: the sender left it to us: the user's default, and 5 s more when files are attached
    return m_settings->popupTimeout() + (urlsOf(idx.data(NM::UrlsRole)).isEmpty() ? 0 : 5000);
}

QVariantMap NotifyEngine::item(const QModelIndex &idx, bool history) const
{
    auto d = [&idx](int role) { return idx.data(role); };
    const bool job = d(NM::TypeRole).toInt() == NM::JobType;
    const uint id = idAt(idx);

    QVariantMap m;
    m[QStringLiteral("id")] = id;
    m[QStringLiteral("summary")] = d(NM::SummaryRole).toString();
    m[QStringLiteral("body")] = bodyMarkup(d(NM::BodyRole).toString());
    m[QStringLiteral("app_name")] = d(NM::ApplicationNameRole).toString();
    m[QStringLiteral("app_icon")] = d(NM::ApplicationIconNameRole).toString();
    m[QStringLiteral("icon")] = d(NM::IconNameRole).toString();
    m[QStringLiteral("has_image")] = !imageOf(d(NM::ImageRole)).isNull();
    m[QStringLiteral("desktop_entry")] = d(NM::DesktopEntryRole).toString();
    m[QStringLiteral("category")] = d(NM::CategoryRole).toString();
    // library flags 1 / 2 / 4 -> the notification spec's 0 / 1 / 2
    const int urgency = job ? NM::NormalUrgency : d(NM::UrgencyRole).toInt();
    m[QStringLiteral("urgency")] = QVariant::fromValue<uchar>(urgency == NM::LowUrgency ? 0 : urgency == NM::CriticalUrgency ? 2 : 1);
    m[QStringLiteral("timeout")] = job ? 0 : d(NM::TimeoutRole).toInt();
    m[QStringLiteral("card_timeout_ms")] = cardTimeoutMs(idx, job);
    m[QStringLiteral("resident")] = d(NM::ResidentRole).toBool();
    m[QStringLiteral("transient")] = d(NM::TransientRole).toBool();
    m[QStringLiteral("user_action_feedback")] = d(NM::UserActionFeedbackRole).toBool();

    QList<NotifyAction> actions;
    const QStringList keys = d(NM::ActionNamesRole).toStringList();
    const QStringList labels = d(NM::ActionLabelsRole).toStringList();
    for (int i = 0; i < keys.size(); ++i)
        actions.append({keys.at(i), i < labels.size() ? labels.at(i) : QString()});
    m[QStringLiteral("actions")] = QVariant::fromValue(actions);
    m[QStringLiteral("has_default_action")] = d(NM::HasDefaultActionRole).toBool();
    m[QStringLiteral("default_action_label")] = d(NM::DefaultActionLabelRole).toString();
    m[QStringLiteral("has_reply")] = d(NM::HasReplyActionRole).toBool();
    m[QStringLiteral("reply_label")] = d(NM::ReplyActionLabelRole).toString();
    m[QStringLiteral("reply_placeholder")] = d(NM::ReplyPlaceholderTextRole).toString();
    m[QStringLiteral("reply_submit_text")] = d(NM::ReplySubmitButtonTextRole).toString();
    m[QStringLiteral("reply_submit_icon")] = d(NM::ReplySubmitButtonIconNameRole).toString();
    m[QStringLiteral("urls")] = urlsOf(d(NM::UrlsRole));
    m[QStringLiteral("wall_ms")] = ms(d(NM::CreatedRole).toDateTime());
    m[QStringLiteral("updated_wall_ms")] = ms(d(NM::UpdatedRole).toDateTime());
    m[QStringLiteral("is_job")] = job;
    // N12 sounds: the hints as the app sent them; the frontend plays (a job has none)
    if (!job) {
        const QVariantMap hints = d(NM::HintsRole).toMap();
        m[QStringLiteral("sound_name")] = hints.value(QStringLiteral("sound-name")).toString();
        m[QStringLiteral("sound_file")] = hints.value(QStringLiteral("sound-file")).toString();
        m[QStringLiteral("suppress_sound")] = hints.value(QStringLiteral("suppress-sound")).toBool();
    }

    if (history) {
        // The library's "dismissed" on a notification is only ever our soft expiry (card hidden, actions kept): it is
        // reported as expired. "dismissed" is the user's X (the overlay copies), or a hidden job.
        const bool libDismissed = d(NM::DismissedRole).toBool();
        m[QStringLiteral("expired")] = d(NM::ExpiredRole).toBool() || (libDismissed && !job);
        m[QStringLiteral("dismissed")] = libDismissed && job;
        m[QStringLiteral("read")] = d(NM::ReadRole).toBool() || m_read.contains(id);
        const QString entry = d(NM::DesktopEntryRole).toString();
        m[QStringLiteral("resolved_entry")] = entry.isEmpty() ? d(NM::NotifyRcNameRole).toString() : entry;
        m[QStringLiteral("configurable")] = d(NM::ConfigurableRole).toBool();
        m[QStringLiteral("configure_label")] = d(NM::ConfigureActionLabelRole).toString();
        m[QStringLiteral("job_running")] = job && d(NM::JobStateRole).toInt() != NM::JobStateStopped;
    }

    if (job) {
        m[QStringLiteral("job_state")] = static_cast<uint>(d(NM::JobStateRole).toInt());
        m[QStringLiteral("job_error")] = static_cast<uint>(d(NM::JobErrorRole).toInt());
        m[QStringLiteral("job_percent")] = static_cast<uint>(d(NM::PercentageRole).toInt());
        m[QStringLiteral("job_suspendable")] = d(NM::SuspendableRole).toBool();
        m[QStringLiteral("job_killable")] = d(NM::KillableRole).toBool();
        if (auto *j = d(NM::JobDetailsRole).value<NotificationManager::Job *>()) {
            m[QStringLiteral("job_error_text")] = j->errorText();
            m[QStringLiteral("job_dest_url")] = j->destUrl().toString();
            m[QStringLiteral("job_effective_dest_url")] = j->effectiveDestUrl().toString();
            m[QStringLiteral("job_speed")] = static_cast<qulonglong>(j->speed());
            m[QStringLiteral("job_processed_bytes")] = static_cast<qulonglong>(j->processedBytes());
            m[QStringLiteral("job_total_bytes")] = static_cast<qulonglong>(j->totalBytes());
            m[QStringLiteral("job_processed_files")] = static_cast<qulonglong>(j->processedFiles());
            m[QStringLiteral("job_total_files")] = static_cast<qulonglong>(j->totalFiles());
            m[QStringLiteral("job_elapsed_ms")] = static_cast<qulonglong>(j->elapsedTime());
            m[QStringLiteral("job_label1")] = j->descriptionLabel1();
            m[QStringLiteral("job_value1")] = j->descriptionValue1();
            m[QStringLiteral("job_label2")] = j->descriptionLabel2();
            m[QStringLiteral("job_value2")] = j->descriptionValue2();
        }
    }
    return m;
}

QList<QVariantMap> NotifyEngine::items(NM *model, bool history) const
{
    QList<QVariantMap> out;
    if (!model)
        return out;
    for (int r = 0; r < model->rowCount(); ++r)
        out.append(item(model->index(r, 0), history));
    return out;
}

QList<QVariantMap> NotifyEngine::GetLive()
{
    return items(m_live, false);
}

QList<QVariantMap> NotifyEngine::GetHistory()
{
    QList<QVariantMap> out = items(m_history, true);
    QSet<uint> have;
    for (const QVariantMap &m : out)
        have.insert(m.value(QStringLiteral("id")).toUInt());
    // M14: the entries the user closed, which the library has deleted
    for (uint id : std::as_const(m_dismissedOrder))
        if (!have.contains(id) && m_dismissed.contains(id))
            out.append(m_dismissed.value(id));
    auto stamp = [](const QVariantMap &m) {
        const qulonglong u = m.value(QStringLiteral("updated_wall_ms")).toULongLong();
        return u ? u : m.value(QStringLiteral("wall_ms")).toULongLong();
    };
    std::stable_sort(out.begin(), out.end(), [&](const QVariantMap &a, const QVariantMap &b) { return stamp(a) > stamp(b); });
    return out;
}

void NotifyEngine::GetImage(uint id, int &width, int &height, QByteArray &rgba)
{
    width = height = 0;
    QImage img;
    if (m_dismissedImages.contains(id)) {
        img = m_dismissedImages.value(id);
    } else {
        QModelIndex idx = find(m_history, id);
        if (idx.isValid())
            img = imageOf(idx.data(NM::ImageRole));
    }
    if (img.isNull()) {
        fail("NotFound", QStringLiteral("item %1 has no image").arg(id));
        return;
    }
    img = img.convertToFormat(QImage::Format_RGBA8888);
    width = img.width();
    height = img.height();
    rgba = QByteArray(reinterpret_cast<const char *>(img.constBits()), static_cast<qsizetype>(img.sizeInBytes()));
}

void NotifyEngine::fail(const char *name, const QString &message)
{
    if (calledFromDBus())
        sendErrorReply(kErrorPrefix + QLatin1String(name), message);
    else
        std::fprintf(stderr, "[notify] %s: %s\n", name, qPrintable(message));
}

// ---- outcomes -----------------------------------------------------------------------------------------------------

void NotifyEngine::snapshotDismissed(const QModelIndex &historyIdx)
{
    const uint id = idAt(historyIdx);
    QVariantMap m = item(historyIdx, true);
    m[QStringLiteral("dismissed")] = true;
    m[QStringLiteral("read")] = true;
    m[QStringLiteral("actions")] = QVariant::fromValue(QList<NotifyAction>());
    m[QStringLiteral("has_default_action")] = false;
    m[QStringLiteral("has_reply")] = false;
    if (!m_dismissed.contains(id))
        m_dismissedOrder.append(id);
    m_dismissed.insert(id, m);
    const QImage img = imageOf(historyIdx.data(NM::ImageRole));
    if (!img.isNull())
        m_dismissedImages.insert(id, img);
}

// M14: a closed notification stays in the history as "dismissed". The sender still gets NotificationClosed(id, 2) from
// close(); our own copy takes the entry's place, so frontends hear "updated", not "removed".
bool NotifyEngine::dismissNotification(uint id)
{
    if (m_dismissed.contains(id))
        return true;
    const Found f = findItem(id);
    const QModelIndex hi = f.idx;
    if (!hi.isValid()) {
        fail("NotFound", QStringLiteral("no item %1").arg(id));
        return false;
    }
    if (f.model == m_live && !isJob(id)) { // the history rules leave it out: nothing to keep, only its card goes
        m_reasons.insert(id, 2);
        m_live->close(hi);
        return true;
    }
    if (isJob(id)) {
        if (hi.data(NM::ClosableRole).toBool()) { // a stopped job: close it
            m_reasons.insert(id, 2);
            m_history->close(hi);
            return true;
        }
        const bool ok = m_history->setData(hi, true, NM::DismissedRole);
        log("[notify] tested: setData(DismissedRole) on a running job -> %llu", ok);
        if (!ok)
            fail("Unsupported", QStringLiteral("this library cannot hide a running job"));
        return ok;
    }
    if (hi.data(NM::ExpiredRole).toBool()) { // nothing to keep: its card is long gone
        m_reasons.insert(id, 2);
        m_history->close(hi);
        return true;
    }
    snapshotDismissed(hi);
    m_reasons.insert(id, 2);
    m_history->close(hi);
    return true;
}

void NotifyEngine::Dismiss(uint id)
{
    dismissNotification(id);
}

void NotifyEngine::InvokeAction(uint id, const QString &key, const QString &activationToken)
{
    if (m_dismissed.contains(id)) {
        fail("Expired", QStringLiteral("item %1 was dismissed: its actions are gone").arg(id));
        return;
    }
    const Found f = findItem(id);
    const QModelIndex hi = f.idx;
    if (!hi.isValid()) {
        fail("NotFound", QStringLiteral("no item %1").arg(id));
        return;
    }
    if (isJob(id)) {
        if (key == QLatin1String("suspend")) {
            JobSuspend(id);
        } else if (key == QLatin1String("resume")) {
            JobResume(id);
        } else if (key == QLatin1String("cancel")) {
            JobCancel(id);
        } else if (key == QLatin1String("open")) {
            auto *job = hi.data(NM::JobDetailsRole).value<NotificationManager::Job *>();
            const QUrl url = job ? job->effectiveDestUrl() : QUrl();
            if (url.isEmpty())
                fail("InvalidAction", QStringLiteral("this job has nothing to open"));
            else
                QDesktopServices::openUrl(url); // not exercised by the private-bus test: it would start a program
        } else {
            fail("InvalidAction", QStringLiteral("unknown job action '%1'").arg(key));
        }
        return;
    }
    if (hi.data(NM::ExpiredRole).toBool()) {
        fail("Expired", QStringLiteral("item %1 expired: its actions are gone").arg(id));
        return;
    }
    if (key == QLatin1String("settings")) {
        if (!hi.data(NM::ConfigurableRole).toBool()) {
            fail("InvalidAction", QStringLiteral("item %1 is not configurable").arg(id));
            return;
        }
        f.model->configure(hi); // takes no activation token; not exercised by the test (it starts kcmshell)
        return;
    }
    if (key == QLatin1String("default")) {
        if (!hi.data(NM::HasDefaultActionRole).toBool()) {
            fail("InvalidAction", QStringLiteral("item %1 has no default action").arg(id));
            return;
        }
    } else if (!hi.data(NM::ActionNamesRole).toStringList().contains(key)) {
        fail("InvalidAction", QStringLiteral("item %1 has no action '%2'").arg(id).arg(key));
        return;
    }
    // Server::invokeAction (unlike Notifications::invokeAction) takes the activation token. tested: with Close it closes
    // even a resident notification, which must keep its actions: so a resident one is invoked without Close and its card
    // is only hidden (soft expiry).
    const bool resident = hi.data(NM::ResidentRole).toBool();
    if (!resident)
        m_reasons.insert(id, 2); // the library tells the app 3 here; frontends must not take it for "revoked"
    // (a Flatpak app's notification has a mapped id: libraryId() gives the library its own back; whether the library then tells the
    // app through the portal was NOT seen on a private bus: it needs a real xdg-desktop-portal)
    NotificationManager::Server::self().invokeAction(libraryId(id), key, activationToken, resident ? NM::None : NM::Close, nullptr);
    if (resident && find(m_live, id).isValid())
        softExpire(id);
}

void NotifyEngine::Reply(uint id, const QString &text)
{
    const Found f = findItem(id);
    const QModelIndex hi = f.idx;
    if (!hi.isValid() || isJob(id)) {
        fail(m_dismissed.contains(id) ? "Expired" : "NotFound", QStringLiteral("no replyable item %1").arg(id));
        return;
    }
    if (hi.data(NM::ExpiredRole).toBool()) {
        fail("Expired", QStringLiteral("item %1 expired").arg(id));
        return;
    }
    if (!hi.data(NM::HasReplyActionRole).toBool()) {
        fail("InvalidAction", QStringLiteral("item %1 has no reply action").arg(id));
        return;
    }
    m_reasons.insert(id, 2); // the library closes it with reason 3 towards the app; frontends hear "dismissed"
    f.model->reply(hi, text, NM::Close);
}

// The same rules as notify/src/model.rs url_opened: resident -> soft expiry; from a popup otherwise closed with reason 2 and
// removed (as KDE); from the history otherwise hard-expired. Entries already expired or dismissed are left as they are.
void NotifyEngine::UrlOpened(uint id, bool fromHistory)
{
    if (isJob(id)) {
        fail("InvalidAction", QStringLiteral("a job has no URLs to open"));
        return;
    }
    const Found f = findItem(id);
    const QModelIndex hi = f.idx;
    if (!hi.isValid()) {
        if (!m_dismissed.contains(id))
            fail("NotFound", QStringLiteral("no item %1").arg(id));
        return;
    }
    if (urlsOf(hi.data(NM::UrlsRole)).isEmpty()) {
        fail("InvalidAction", QStringLiteral("item %1 has no URLs").arg(id));
        return;
    }
    setRead(id, f.model == m_history ? hi : QModelIndex());
    if (hi.data(NM::ExpiredRole).toBool() || hi.data(NM::DismissedRole).toBool())
        return;
    if (hi.data(NM::ResidentRole).toBool()) {
        softExpire(id);
    } else if (fromHistory) {
        f.model->expire(hi);
    } else {
        m_reasons.insert(id, 2);
        f.model->close(hi);
    }
}

// Soft expiry: the card goes, nothing is sent to the app, the actions stay usable. The library has no call for it: this
// uses DismissedRole (tested; the result is logged once). False when the model refused.
bool NotifyEngine::softExpire(uint id)
{
    const Found f = findItem(id);
    const QModelIndex hi = f.idx;
    if (!hi.isValid())
        return false;
    const bool ok = f.model->setData(hi, true, NM::DismissedRole);
    static bool logged = false;
    if (!logged) {
        logged = true;
        log("[notify] tested: setData(DismissedRole) on a notification -> %llu", ok);
    }
    if (ok && !hi.data(NM::DismissedRole).toBool())
        return false;
    if (ok)
        note(id, Kind::Updated);
    return ok;
}

// ---- popup cards --------------------------------------------------------------------------------------------------

void NotifyEngine::CardShown(uint id)
{
    const QModelIndex li = find(m_live, id);
    if (!li.isValid()) {
        fail("NotFound", QStringLiteral("no live item %1").arg(id));
        return;
    }
    if (!isJob(id))
        m_live->stopTimeout(li);
}

void NotifyEngine::CardTimeout(uint id)
{
    const QModelIndex li = find(m_live, id);
    if (!li.isValid()) {
        fail("NotFound", QStringLiteral("no live item %1").arg(id));
        return;
    }
    if (isJob(id)) {
        // a job's card times out by hiding; the job itself goes on
        const bool ok = m_live->setData(li, true, NM::DismissedRole);
        log("[notify] tested: setData(DismissedRole) for a job card timeout -> %llu", ok);
        return;
    }
    // The same rule as notify/src/spec.rs timeout_is_soft: resident, or any action and not transient -> soft (nothing is
    // sent, the actions stay); otherwise hard. tested: the library's expire() is always hard (reason 1, actions stripped,
    // even for a resident notification), so the soft case needs softExpire().
    const bool anyAction = !li.data(NM::ActionNamesRole).toStringList().isEmpty() || li.data(NM::HasDefaultActionRole).toBool()
        || li.data(NM::HasReplyActionRole).toBool();
    const bool soft = li.data(NM::ResidentRole).toBool() || (anyAction && !li.data(NM::TransientRole).toBool());
    if (soft && softExpire(id))
        return;
    m_live->expire(li);
}

void NotifyEngine::CardGone(uint id)
{
    const QModelIndex li = find(m_live, id);
    if (!li.isValid()) {
        fail("NotFound", QStringLiteral("no live item %1").arg(id));
        return;
    }
    if (!isJob(id))
        m_live->startTimeout(li);
}

// ---- read state and clearing --------------------------------------------------------------------------------------

void NotifyEngine::setRead(uint id, const QModelIndex &historyIdx)
{
    if (historyIdx.isValid()) {
        const bool ok = m_history->setData(historyIdx, true, NM::ReadRole);
        static bool logged = false;
        if (!logged) {
            logged = true;
            log("[notify] tested: setData(ReadRole) -> %llu", ok);
        }
        if (ok && historyIdx.data(NM::ReadRole).toBool())
            return;
    }
    m_read.insert(id); // the model did not take it: our own set, applied in item()
    if (historyIdx.isValid())
        note(id, Kind::Updated);
}

void NotifyEngine::MarkRead(uint id)
{
    const QModelIndex hi = find(m_history, id);
    if (!hi.isValid()) {
        // a dismissed entry is already read; a live one the history rules leave out has no history entry to mark
        if (!m_dismissed.contains(id) && !find(m_live, id).isValid())
            fail("NotFound", QStringLiteral("no item %1").arg(id));
        return;
    }
    setRead(id, hi);
}

void NotifyEngine::MarkAllRead()
{
    for (int r = 0; r < m_history->rowCount(); ++r) {
        const QModelIndex hi = m_history->index(r, 0);
        setRead(idAt(hi), hi);
    }
    const QDateTime now = QDateTime::currentDateTime();
    m_history->setLastRead(now);
    m_live->setLastRead(now);
    m_history->hideInhibitionSummary();
}

void NotifyEngine::Clear(const QList<uint> &ids)
{
    for (uint id : ids) {
        if (m_dismissed.remove(id)) {
            m_dismissedImages.remove(id);
            m_dismissedOrder.removeAll(id);
            note(id, Kind::Removed, 4);
            continue;
        }
        const QModelIndex hi = find(m_history, id);
        if (!hi.isValid() || (isJob(id) && !hi.data(NM::ClosableRole).toBool()))
            continue; // gone already, or a running job: it is not cleared
        m_reasons.insert(id, 4);
        m_history->close(hi);
    }
}

void NotifyEngine::ClearAll()
{
    for (uint id : std::as_const(m_dismissedOrder))
        if (m_dismissed.contains(id))
            note(id, Kind::Removed, 4);
    m_dismissed.clear();
    m_dismissedImages.clear();
    m_dismissedOrder.clear();
    QList<uint> ids;
    for (int r = 0; r < m_history->rowCount(); ++r) {
        const QModelIndex hi = m_history->index(r, 0);
        const uint id = idAt(hi);
        if (!isJob(id) || hi.data(NM::ClosableRole).toBool())
            ids.append(id);
    }
    for (uint id : std::as_const(ids))
        m_reasons.insert(id, 4);
    m_history->clear(NM::ClearExpired); // the library can only clear the expired ones itself
    for (uint id : std::as_const(ids)) {
        const QModelIndex hi = find(m_history, id);
        if (hi.isValid())
            m_history->close(hi);
    }
}

// ---- history panel, fullscreen ------------------------------------------------------------------------------------

void NotifyEngine::HistoryShown(const QString &output, int width)
{
    NotifyPanel now;
    if (width > 0) {
        now.output = output;
        now.width = width;
    }
    const bool wasOpen = m_panel.width > 0;
    if (now.width > 0)
        m_history->hideInhibitionSummary(); // opening it: the user is looking at what was missed
    else if (wasOpen) {
        const QDateTime t = QDateTime::currentDateTime();
        m_history->setLastRead(t);
        m_live->setLastRead(t);
    }
    if (m_panel.output == now.output && m_panel.width == now.width)
        return;
    m_panel = now;
    emit HistoryPanelChanged(m_panel.output, m_panel.width);
}

void NotifyEngine::ToggleHistory(const QString &activationToken)
{
    emit HistoryToggleRequested(activationToken);
}

void NotifyEngine::SetFullscreenOutputs(const QStringList &outputs)
{
    if (outputs == m_fullscreenOutputs)
        return;
    m_fullscreenOutputs = outputs;
    // Only for the popup cards (which outputs to keep clear). The do-not-disturb trigger is the FOCUSED window
    // (SetFullscreenFocused), as in Plasma and in the Rust engine.
    emit FullscreenChanged(fullscreenOutputs());
}

// The focused window is fullscreen: the "fullscreen" reason of do-not-disturb. Kept here, not in Settings::setFullscreenFocused:
// that setter only stores a true while the library's own global WhenFullscreen flag is set, which it is not in this process
// (observed 2026-11-30 on a private bus with WhenFullscreen=true in plasmanotifyrc), so it never turned on.
void NotifyEngine::SetFullscreenFocused(bool fullscreen)
{
    if (fullscreen == m_fullscreenFocused)
        return;
    m_fullscreenFocused = fullscreen;
    dndMaybeChanged();
}

// The screens are mirrored (the frontend sees the monitors; libnotificationmanager tracks nothing itself, Plasma's applet
// feeds this flag): the "mirrored" reason of do-not-disturb.
void NotifyEngine::SetScreensMirrored(bool mirrored)
{
    if (mirrored == m_screensMirrored)
        return;
    m_screensMirrored = mirrored;
    dndMaybeChanged();
}

// Like Plasma's popups, ours go above fullscreen windows when [DoNotDisturb] WhenFullscreen is off: then no output is kept clear.
QStringList NotifyEngine::fullscreenOutputs() const
{
    return m_settings->inhibitNotificationsWhenFullscreen() ? m_fullscreenOutputs : QStringList();
}

// ---- jobs ---------------------------------------------------------------------------------------------------------

void NotifyEngine::JobCancel(uint id)
{
    const QModelIndex hi = find(m_history, id);
    if (!hi.isValid() || !isJob(id))
        return fail(isJob(id) ? "NotFound" : "InvalidAction", QStringLiteral("no job %1").arg(id));
    if (!hi.data(NM::KillableRole).toBool())
        return fail("NotAllowed", QStringLiteral("job %1 cannot be cancelled").arg(id));
    m_history->killJob(hi);
}

void NotifyEngine::JobSuspend(uint id)
{
    const QModelIndex hi = find(m_history, id);
    if (!hi.isValid() || !isJob(id))
        return fail(isJob(id) ? "NotFound" : "InvalidAction", QStringLiteral("no job %1").arg(id));
    if (!hi.data(NM::SuspendableRole).toBool())
        return fail("NotAllowed", QStringLiteral("job %1 cannot be suspended").arg(id));
    m_history->suspendJob(hi);
}

void NotifyEngine::JobResume(uint id)
{
    const QModelIndex hi = find(m_history, id);
    if (!hi.isValid() || !isJob(id))
        return fail(isJob(id) ? "NotFound" : "InvalidAction", QStringLiteral("no job %1").arg(id));
    if (!hi.data(NM::SuspendableRole).toBool())
        return fail("NotAllowed", QStringLiteral("job %1 cannot be resumed").arg(id));
    m_history->resumeJob(hi);
}

// ---- properties ---------------------------------------------------------------------------------------------------

qulonglong NotifyEngine::lastReadMs() const
{
    return m_history ? ms(m_history->lastRead()) : 0;
}

bool NotifyEngine::outcomesAllowed() const
{
    return NotificationManager::Server::self().isValid();
}

NotifyJobProgress NotifyEngine::jobProgress() const
{
    if (!m_history)
        return {};
    return {static_cast<uint>(m_history->activeJobsCount()), static_cast<uint>(m_history->jobsPercentage())};
}

// ---- change signals -----------------------------------------------------------------------------------------------

void NotifyEngine::note(uint id, Kind kind, uint reason)
{
    auto it = m_pending.find(id);
    if (it == m_pending.end()) {
        m_pending.insert(id, {kind, reason});
    } else if (kind == Kind::Removed) {
        *it = {Kind::Removed, reason};
    } else if (kind == Kind::Added) {
        if (it->kind == Kind::Removed)
            it->kind = Kind::Updated; // taken out and put back in one turn: a replace
        else
            it->kind = Kind::Added;
    }
    m_flushTimer.start();
}

void NotifyEngine::flush()
{
    const auto pending = m_pending;
    m_pending.clear();
    for (auto it = pending.cbegin(); it != pending.cend(); ++it) {
        const uint id = it.key();
        switch (it->kind) {
        case Kind::Added:
            emit NotificationAdded(id);
            break;
        case Kind::Updated:
            emit NotificationUpdated(id);
            break;
        case Kind::Removed:
        {
            const uint learned = m_reasons.take(id); // a reason that arrived after the row went wins
            emit NotificationRemoved(id, learned ? learned : it->reason);
            break;
        }
        }
    }
}

void NotifyEngine::watchModel(NM *model, bool isHistory)
{
    auto idsOf = [this, model](int first, int last) {
        QList<uint> ids;
        for (int r = first; r <= last; ++r)
            ids.append(idAt(model->index(r, 0)));
        return ids;
    };
    connect(model, &QAbstractItemModel::rowsInserted, this, [=](const QModelIndex &, int first, int last) {
        for (uint id : idsOf(first, last))
            note(id, (isHistory || !find(m_history, id).isValid()) ? Kind::Added : Kind::Updated);
    });
    connect(model, &QAbstractItemModel::rowsAboutToBeRemoved, this, [=](const QModelIndex &, int first, int last) {
        for (uint id : idsOf(first, last)) {
            const bool kept = m_dismissed.contains(id) || (!isHistory && find(m_history, id).isValid());
            if (kept) {
                note(id, Kind::Updated);
            } else {
                // reason: what we or Server::notificationRemoved recorded, else 3 (the sender withdrew it)
                const uint reason = m_reasons.value(id, 3);
                note(id, Kind::Removed, reason);
            }
        }
    });
    connect(model, &QAbstractItemModel::dataChanged, this, [=](const QModelIndex &tl, const QModelIndex &br) {
        for (uint id : idsOf(tl.row(), br.row()))
            note(id, Kind::Updated);
    });
}

// ---- DND and filters ----------------------------------------------------------------------------------------------

NotifyEngine::DndState NotifyEngine::dndState() const
{
    DndState s;
    const qint64 now = QDateTime::currentSecsSinceEpoch();
    const QDateTime until = m_settings->notificationsInhibitedUntil();
    QStringList why;
    if (until.isValid() && until.toSecsSinceEpoch() > now) {
        s.until = until.toSecsSinceEpoch();
        why << QStringLiteral("manual");
    }
    if (m_settings->notificationsInhibitedByApplication()) {
        why << QStringLiteral("app");
        s.apps = m_settings->notificationInhibitionApplications();
        s.appReasons = m_settings->notificationInhibitionReasons();
    }
    if (m_settings->inhibitNotificationsWhenFullscreen() && m_fullscreenFocused)
        why << QStringLiteral("fullscreen");
    if (m_settings->inhibitNotificationsWhenScreensMirrored() && m_screensMirrored)
        why << QStringLiteral("mirrored");
    // Not covered here: "while screen sharing" (xdg-desktop-portal-kde inhibits through Inhibit, which shows as "app").
    s.on = !why.isEmpty();
    s.reason = why.value(0);
    return s;
}

void NotifyEngine::GetDnd(bool &on, QString &reason, qlonglong &until, QStringList &apps, QStringList &appReasons)
{
    const DndState s = dndState();
    on = s.on;
    reason = s.reason;
    until = s.until;
    apps = s.apps;
    appReasons = s.appReasons;
}

void NotifyEngine::SetDnd(bool on, qlonglong untilUnix)
{
    if (on) {
        const qint64 now = QDateTime::currentSecsSinceEpoch();
        const qint64 until = untilUnix == 0 ? now + 365 * 24 * 3600 : untilUnix; // 0: "until manually disabled"
        if (until <= now)
            return fail("NotAllowed", QStringLiteral("the end time is not in the future"));
        m_settings->setNotificationsInhibitedUntil(QDateTime::fromSecsSinceEpoch(until));
    } else {
        m_settings->resetNotificationsInhibitedUntil();
        m_settings->revokeApplicationInhibitions(); // the applications are not told
        m_screensMirrored = false;
        m_fullscreenFocused = false;
    }
    m_settings->save();
    if (m_settings->dirty())
        return fail("NotAllowed", QStringLiteral("plasmanotifyrc could not be written"));
    dndMaybeChanged();
}

void NotifyEngine::dndMaybeChanged()
{
    if (!m_settings || !m_history)
        return;
    const DndState s = dndState();
    const QString signature = QStringList{QString::number(s.on), s.reason, QString::number(s.until), s.apps.join(QLatin1Char('\n')),
                                          s.appReasons.join(QLatin1Char('\n'))}
                                  .join(QLatin1Char('|'));
    armUntilTimer();
    if (signature == m_dndSignature)
        return;
    m_dndSignature = signature;
    const bool wasOn = m_dndOn;
    m_dndOn = s.on;
    NotificationManager::Server::self().setInhibited(s.on); // what apps are told (the spec's "Inhibited" property)
    applyFilters();
    emit DndChanged();
    if (wasOn && !s.on) {
        // the card that tells about what arrived during DND
        m_history->showInhibitionSummary(m_settings->lowPriorityHistory() ? NM::LowUrgency : NM::NormalUrgency,
                                         m_settings->historyBlacklistedApplications(), m_settings->historyBlacklistedServices());
    }
}

void NotifyEngine::armUntilTimer()
{
    const QDateTime until = m_settings->notificationsInhibitedUntil();
    const qint64 left = until.isValid() ? until.toMSecsSinceEpoch() - QDateTime::currentMSecsSinceEpoch() : 0;
    if (left <= 0) {
        m_untilTimer.stop();
        return;
    }
    // a QTimer holds at most INT_MAX ms (about 24 days): wake up then and arm again
    m_untilTimer.start(static_cast<int>(std::min<qint64>(left + 50, INT_MAX)));
}

void NotifyEngine::applyFilters()
{
    if (!m_live || !m_history || !m_settings)
        return;
    const bool dnd = m_dndOn;

    NM::Urgencies popup = NM::NormalUrgency | NM::CriticalUrgency;
    if (!dnd && m_settings->lowPriorityPopups())
        popup |= NM::LowUrgency;
    if (dnd)
        popup = m_settings->criticalPopupsInDoNotDisturbMode() ? NM::Urgencies(NM::CriticalUrgency) : NM::Urgencies();
    m_live->setUrgencies(popup);
    m_live->setBlacklistedDesktopEntries(m_settings->popupBlacklistedApplications());
    m_live->setBlacklistedNotifyRcNames(m_settings->popupBlacklistedServices());
    m_live->setWhitelistedDesktopEntries(dnd ? m_settings->doNotDisturbPopupWhitelistedApplications() : QStringList());
    m_live->setWhitelistedNotifyRcNames(dnd ? m_settings->doNotDisturbPopupWhitelistedServices() : QStringList());
    m_live->setShowJobs(m_settings->jobsInNotifications());

    // tested: with the system's /etc/xdg/plasmanotifyrc ("@other" has ShowInHistory=false) a notification from an app
    // without a desktop-entry hint is in the popup model but never in the history model: that is Plasma's own rule.
    NM::Urgencies hist = NM::NormalUrgency | NM::CriticalUrgency;
    if (m_settings->lowPriorityHistory())
        hist |= NM::LowUrgency;
    m_history->setUrgencies(hist);
    m_history->setBlacklistedDesktopEntries(m_settings->historyBlacklistedApplications());
    m_history->setBlacklistedNotifyRcNames(m_settings->historyBlacklistedServices());
    m_history->setShowJobs(m_settings->jobsInNotifications());
}
