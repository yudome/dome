#include <QApplication>
#include <QWidget>
#include <QVBoxLayout>
#include <QHBoxLayout>
#include <QGridLayout>
#include <QLabel>
#include <QPushButton>
#include <QToolButton>
#include <QLineEdit>
#include <QTextEdit>
#include <QCheckBox>
#include <QRadioButton>
#include <QSlider>
#include <QComboBox>
#include <QProgressBar>
#include <QStyle>
#include <QIcon>
#include <QFile>
#include <QFrame>
#include <QListWidget>
#include <QTabWidget>
#include <QGroupBox>
#include <QPalette>
#include <QColor>

static QLabel *label(const QString &text, int size = 0, bool bold = false) {
    auto *l = new QLabel(text);
    l->setAccessibleName(text);
    l->setSizePolicy(QSizePolicy::Maximum, QSizePolicy::Maximum);
    l->setAlignment(Qt::AlignLeft | Qt::AlignVCenter);
    if (size > 0) {
        QFont f = l->font();
        f.setPointSize(size);
        f.setBold(bold);
        l->setFont(f);
    }
    return l;
}

static QPushButton *button(const QString &text) {
    auto *b = new QPushButton(text);
    b->setAccessibleName(text);
    return b;
}

static QToolButton *iconButton(QStyle::StandardPixmap sp, const QString &name, int size = 22) {
    auto *b = new QToolButton();
    b->setIcon(QApplication::style()->standardIcon(sp));
    b->setIconSize(QSize(size, size));
    b->setAccessibleName(name);
    b->setToolTip(name);
    return b;
}

static QLabel *iconLabel(QStyle::StandardPixmap sp, const QString &name, int size = 28) {
    auto *l = new QLabel();
    l->setPixmap(QApplication::style()->standardIcon(sp).pixmap(size, size));
    l->setAccessibleName(name);
    l->setSizePolicy(QSizePolicy::Fixed, QSizePolicy::Fixed);
    l->setAlignment(Qt::AlignLeft | Qt::AlignVCenter);
    return l;
}

static QCheckBox *check(const QString &text, bool on = false) {
    auto *c = new QCheckBox(text);
    c->setChecked(on);
    c->setAccessibleName(text);
    return c;
}

static QRadioButton *radio(const QString &text, bool on = false) {
    auto *r = new QRadioButton(text);
    r->setChecked(on);
    r->setAccessibleName(text);
    return r;
}

static QWidget *accentBox(QWidget *w, const char *name) {
    w->setObjectName(name);
    return w;
}

static QWidget *dashboardPage() {
    auto *root = new QWidget;
    auto *v = new QVBoxLayout(root);
    v->setContentsMargins(26, 24, 26, 24);
    v->setSpacing(14);

    auto *head = new QHBoxLayout;
    auto *title = label("Home Dashboard", 20, true);
    head->addWidget(title);
    head->addStretch();
    head->addWidget(new QLineEdit("Search files and apps"));
    auto *searchBtn = iconButton(QStyle::SP_FileDialogContentsView, "Search");
    head->addWidget(searchBtn);
    head->addWidget(iconButton(QStyle::SP_BrowserReload, "Refresh"));
    head->addWidget(button("Sign out"));
    v->addLayout(head);

    auto *cards = new QHBoxLayout;
    for (int i = 0; i < 3; ++i) {
        auto *card = new QGroupBox;
        auto *cv = new QVBoxLayout(card);
        auto *top = new QHBoxLayout;
        QStyle::StandardPixmap sp = i == 0 ? QStyle::SP_ComputerIcon : (i == 1 ? QStyle::SP_DirHomeIcon : QStyle::SP_DriveHDIcon);
        top->addWidget(iconLabel(sp, i == 0 ? "Device icon" : (i == 1 ? "Folder icon" : "Drive icon"), 34));
        top->addWidget(label(i == 0 ? "System" : (i == 1 ? "Storage" : "Network"), 12, true));
        cv->addLayout(top);
        cv->addWidget(label(i == 0 ? "Up to date" : (i == 1 ? "128 GB free" : "Connected"), 10));
        auto *bar = new QProgressBar;
        bar->setValue(i == 0 ? 72 : (i == 1 ? 56 : 88));
        bar->setTextVisible(false);
        cv->addWidget(bar);
        cv->addWidget(button(i == 0 ? "Open settings" : (i == 1 ? "Manage storage" : "View network")));
        cards->addWidget(card);
    }
    v->addLayout(cards);

    auto *tabs = new QTabWidget;
    auto *recent = new QWidget;
    auto *rv = new QVBoxLayout(recent);
    rv->addWidget(label("Recent documents", 11, true));
    auto *list = new QListWidget;
    list->addItems({"Quarterly report.pdf", "Project notes.txt", "Design sketch.png", "Team roster.csv"});
    list->setAccessibleName("Recent documents list");
    rv->addWidget(list);
    tabs->addTab(recent, "Recent");
    auto *tasks = new QWidget;
    auto *tv = new QVBoxLayout(tasks);
    tv->addWidget(check("Back up documents", true));
    tv->addWidget(check("Update software", false));
    tv->addWidget(check("Clean temporary files", false));
    tv->addWidget(label("Daily goal", 10));
    auto *sl = new QSlider(Qt::Horizontal);
    sl->setValue(65);
    sl->setAccessibleName("Daily goal");
    tv->addWidget(sl);
    tabs->addTab(tasks, "Tasks");
    v->addWidget(tabs, 1);

    auto *foot = new QHBoxLayout;
    auto *link = new QLabel("<a href=\"https://example.org\">Open help center</a>");
    link->setOpenExternalLinks(true);
    link->setAccessibleName("Open help center");
    foot->addWidget(link);
    foot->addStretch();
    foot->addWidget(button("Details"));
    foot->addWidget(button("Close"));
    v->addLayout(foot);
    return root;
}

static QWidget *mediaPage() {
    auto *root = new QWidget;
    auto *v = new QVBoxLayout(root);
    v->setContentsMargins(28, 24, 28, 24);
    v->setSpacing(14);
    auto *top = new QHBoxLayout;
    top->addWidget(label("Music Player", 20, true));
    top->addStretch();
    top->addWidget(iconButton(QStyle::SP_BrowserReload, "Shuffle", 20));
    top->addWidget(iconButton(QStyle::SP_ArrowUp, "Minimize", 20));
    v->addLayout(top);

    auto *body = new QHBoxLayout;
    auto *cover = new QLabel;
    cover->setPixmap(QApplication::style()->standardIcon(QStyle::SP_MediaPlay).pixmap(160, 160));
    cover->setAlignment(Qt::AlignCenter);
    cover->setAccessibleName("Album art");
    cover->setMinimumSize(220, 220);
    body->addWidget(cover);
    auto *info = new QVBoxLayout;
    info->addWidget(label("Evening Sessions", 16, true));
    info->addWidget(label("Track 4 - City Lights", 11));
    info->addWidget(label("Now playing", 9));
    auto *seek = new QSlider(Qt::Horizontal);
    seek->setValue(37);
    seek->setAccessibleName("Playback position");
    info->addWidget(seek);
    auto *controls = new QHBoxLayout;
    controls->addWidget(iconButton(QStyle::SP_MediaSkipBackward, "Previous"));
    controls->addWidget(iconButton(QStyle::SP_MediaPlay, "Play"));
    controls->addWidget(iconButton(QStyle::SP_MediaSkipForward, "Next"));
    controls->addWidget(iconButton(QStyle::SP_MediaVolume, "Volume"));
    auto *vol = new QSlider(Qt::Horizontal);
    vol->setValue(70);
    vol->setAccessibleName("Volume");
    vol->setFixedWidth(160);
    controls->addWidget(vol);
    info->addLayout(controls);
    auto *opts = new QHBoxLayout;
    opts->addWidget(check("Repeat playlist", true));
    opts->addWidget(check("Crossfade", false));
    info->addLayout(opts);
    auto *row = new QHBoxLayout;
    row->addWidget(button("Add to queue"));
    row->addWidget(button("Browse library"));
    info->addLayout(row);
    info->addStretch();
    body->addLayout(info, 1);
    v->addLayout(body, 1);

    auto *tabs = new QTabWidget;
    auto *queue = new QListWidget;
    queue->addItems({"City Lights", "Northern Line", "Slow Morning", "Paper Planes", "Afterglow"});
    queue->setCurrentRow(0);
    tabs->addTab(queue, "Queue");
    auto *devices = new QWidget;
    auto *dv = new QVBoxLayout(devices);
    dv->addWidget(radio("Built-in speakers", true));
    dv->addWidget(radio("Headphones", false));
    dv->addWidget(radio("Living room speaker", false));
    auto *eq = new QSlider(Qt::Horizontal);
    eq->setValue(50);
    eq->setAccessibleName("Equalizer");
    dv->addWidget(eq);
    tabs->addTab(devices, "Output");
    v->addWidget(tabs, 1);
    return root;
}

static QWidget *chatPage() {
    auto *root = new QWidget;
    auto *v = new QVBoxLayout(root);
    v->setContentsMargins(22, 20, 22, 20);
    v->setSpacing(12);
    auto *top = new QHBoxLayout;
    top->addWidget(label("Team Chat", 18, true));
    top->addStretch();
    top->addWidget(iconButton(QStyle::SP_FileDialogNewFolder, "New conversation"));
    top->addWidget(iconButton(QStyle::SP_FileDialogDetailedView, "Show sidebar"));
    top->addWidget(button("Settings"));
    v->addLayout(top);

    auto *body = new QHBoxLayout;
    auto *side = new QVBoxLayout;
    auto *search = new QLineEdit;
    search->setPlaceholderText("Search conversations");
    search->setAccessibleName("Search conversations");
    side->addWidget(search);
    auto *contacts = new QListWidget;
    contacts->addItems({"Design Team", "Alex Morgan", "Project Room", "Support", "Weekend Plans", "Announcements"});
    contacts->setCurrentRow(1);
    contacts->setAccessibleName("Conversations");
    side->addWidget(contacts, 1);
    side->addWidget(check("Show offline contacts", false));
    side->addWidget(button("New message"));
    body->addLayout(side, 1);

    auto *panel = new QVBoxLayout;
    auto *header = new QHBoxLayout;
    header->addWidget(iconLabel(QStyle::SP_FileDialogDetailedView, "Contact avatar", 26));
    header->addWidget(label("Alex Morgan", 12, true));
    header->addStretch();
    header->addWidget(button("Mute"));
    header->addWidget(button("More"));
    panel->addLayout(header);

    auto *messages = new QListWidget;
    messages->addItems({"10:02  Alex: The mockups are ready for review.",
                       "10:04  You: Great, I will check the settings page first.",
                       "10:05  Alex: Sounds good. Let me know if anything looks off.",
                       "10:09  You: The typography looks clean. Could we adjust the spacing?",
                       "10:11  Alex: Sure, I will update the spacing tokens this afternoon."});
    messages->setAccessibleName("Messages");
    messages->setMinimumHeight(260);
    panel->addWidget(messages, 1);

    auto *compose = new QHBoxLayout;
    auto *input = new QLineEdit;
    input->setPlaceholderText("Type a message");
    input->setAccessibleName("Message input");
    compose->addWidget(input, 1);
    compose->addWidget(iconButton(QStyle::SP_ArrowUp, "Attach file"));
    compose->addWidget(button("Send"));
    panel->addLayout(compose);
    auto *opts = new QHBoxLayout;
    opts->addWidget(check("Enter to send", true));
    opts->addWidget(check("Spell check", true));
    opts->addWidget(check("Desktop notifications", false));
    opts->addWidget(label("Format: Plain text"));
    panel->addLayout(opts);
    body->addLayout(panel, 3);
    v->addLayout(body, 1);
    return root;
}

static QWidget *settingsPage() {
    auto *root = new QWidget;
    auto *body = new QHBoxLayout(root);
    body->setContentsMargins(0, 0, 0, 0);
    auto *side = new QVBoxLayout;
    side->setContentsMargins(18, 20, 18, 20);
    side->addWidget(label("Settings", 18, true));
    const char *navs[] = {"General", "Appearance", "Sound", "Network", "Accounts", "Privacy", "Updates"};
    for (int i = 0; i < 7; ++i) {
        auto *b = button(navs[i]);
        b->setFlat(true);
        side->addWidget(b);
    }
    side->addStretch();
    side->addWidget(button("About"));
    body->addLayout(side, 1);

    auto *panel = new QVBoxLayout;
    panel->setContentsMargins(24, 20, 24, 20);
    panel->addWidget(label("Appearance", 18, true));
    panel->addWidget(label("Theme", 10, true));
    auto *theme = new QComboBox;
    theme->addItems({"Default light", "Dark", "High contrast"});
    theme->setAccessibleName("Theme");
    panel->addWidget(theme);
    panel->addWidget(label("Accent color", 10, true));
    auto *color = new QComboBox;
    color->addItems({"Blue", "Green", "Purple", "Orange"});
    color->setAccessibleName("Accent color");
    panel->addWidget(color);
    panel->addWidget(label("Text size", 10, true));
    auto *textSize = new QSlider(Qt::Horizontal);
    textSize->setValue(45);
    textSize->setAccessibleName("Text size");
    panel->addWidget(textSize);
    panel->addWidget(label("Icon size", 10, true));
    auto *iconSize = new QSlider(Qt::Horizontal);
    iconSize->setValue(30);
    iconSize->setAccessibleName("Icon size");
    panel->addWidget(iconSize);
    panel->addWidget(check("Enable animations", true));
    panel->addWidget(check("Reduce motion", false));
    panel->addWidget(check("Show hidden files", false));
    panel->addWidget(check("Use dark title bars", true));
    panel->addWidget(radio("Left sidebar", true));
    panel->addWidget(radio("Top bar", false));
    auto *row = new QHBoxLayout;
    row->addWidget(button("Reset to defaults"));
    row->addStretch();
    row->addWidget(button("Cancel"));
    row->addWidget(button("Apply"));
    panel->addLayout(row);
    panel->addWidget(label("Changes apply to all applications.", 9));
    auto *dl = new QLabel("<a href=\"https://example.org/themes\">Theme documentation</a>");
    dl->setAccessibleName("Theme documentation");
    panel->addWidget(dl);
    panel->addStretch();
    body->addLayout(panel, 3);
    return root;
}

static QWidget *filesPage() {
    auto *root = new QWidget;
    auto *v = new QVBoxLayout(root);
    v->setContentsMargins(18, 16, 18, 16);
    v->setSpacing(10);
    auto *bar = new QHBoxLayout;
    bar->addWidget(iconButton(QStyle::SP_ArrowBack, "Back"));
    bar->addWidget(iconButton(QStyle::SP_ArrowForward, "Forward"));
    bar->addWidget(iconButton(QStyle::SP_ArrowUp, "Up"));
    auto *loc = new QLineEdit("/home/user/Documents");
    loc->setAccessibleName("Location");
    bar->addWidget(loc, 1);
    bar->addWidget(iconButton(QStyle::SP_FileDialogContentsView, "Search"));
    bar->addWidget(iconButton(QStyle::SP_FileDialogListView, "List view"));
    bar->addWidget(iconButton(QStyle::SP_FileDialogDetailedView, "Grid view"));
    bar->addWidget(button("New folder"));
    v->addLayout(bar);

    auto *side = new QHBoxLayout;
    const char *places[] = {"Home", "Desktop", "Documents", "Downloads", "Pictures", "Music", "Trash"};
    for (int i = 0; i < 7; ++i) {
        auto *b = new QToolButton;
        b->setText(places[i]);
        b->setToolButtonStyle(Qt::ToolButtonTextBesideIcon);
        b->setIcon(QApplication::style()->standardIcon(i == 0 ? QStyle::SP_DirHomeIcon : (i == 6 ? QStyle::SP_TrashIcon : QStyle::SP_DirIcon)));
        b->setAccessibleName(places[i]);
        side->addWidget(b);
    }
    v->addLayout(side);

    auto *grid = new QGridLayout;
    const char *files[] = {"Reports", "Invoices", "Photos", "Projects", "Notes", "Archive", "Shared", "Templates", "Drafts"};
    for (int i = 0; i < 9; ++i) {
        auto *cell = new QVBoxLayout;
        auto *ic = iconLabel(i == 2 ? QStyle::SP_FileDialogContentsView : (i % 3 == 0 ? QStyle::SP_DirIcon : QStyle::SP_FileIcon),
                             QString(files[i]) + " icon", 38);
        ic->setAlignment(Qt::AlignCenter);
        cell->addWidget(ic);
        auto *name = label(files[i], 10);
        name->setAlignment(Qt::AlignCenter);
        cell->addWidget(name);
        auto *meta = label(i == 2 ? "12 items" : "Folder", 8);
        meta->setAlignment(Qt::AlignCenter);
        cell->addWidget(meta);
        grid->addLayout(cell, i / 3, i % 3);
    }
    v->addLayout(grid, 1);

    auto *bottom = new QHBoxLayout;
    bottom->addWidget(label("9 items selected", 9));
    bottom->addWidget(new QLineEdit("Filter files"));
    bottom->addStretch();
    bottom->addWidget(button("Open"));
    bottom->addWidget(button("Properties"));
    v->addLayout(bottom);
    return root;
}

int main(int argc, char **argv) {
    QApplication app(argc, argv);
    QString variant = argc > 1 ? QString::fromLocal8Bit(argv[1]) : QStringLiteral("dashboard");
    bool dark = false;
    for (int i = 2; i < argc; ++i) {
        if (QString::fromLocal8Bit(argv[i]) == "--dark") dark = true;
    }
    app.setApplicationName("qt-" + variant);
    app.setApplicationDisplayName("qt-" + variant);
    if (dark) {
        QPalette p = app.palette();
        p.setColor(QPalette::Window, QColor("#1e1e2e"));
        p.setColor(QPalette::WindowText, QColor("#cdd6f4"));
        p.setColor(QPalette::Base, QColor("#181825"));
        p.setColor(QPalette::AlternateBase, QColor("#313244"));
        p.setColor(QPalette::Text, QColor("#cdd6f4"));
        p.setColor(QPalette::Button, QColor("#313244"));
        p.setColor(QPalette::ButtonText, QColor("#cdd6f4"));
        p.setColor(QPalette::Highlight, QColor("#89b4fa"));
        p.setColor(QPalette::HighlightedText, QColor("#11111b"));
        p.setColor(QPalette::PlaceholderText, QColor("#7f849c"));
        app.setPalette(p);
    }
    const char *cssPath = getenv("QT_DEMO_CSS");
    if (cssPath) {
        QFile f(cssPath);
        if (f.open(QIODevice::ReadOnly)) app.setStyleSheet(QString::fromUtf8(f.readAll()));
    }
    QWidget *page;
    if (variant == "media") page = mediaPage();
    else if (variant == "chat") page = chatPage();
    else if (variant == "settings") page = settingsPage();
    else if (variant == "files") page = filesPage();
    else page = dashboardPage();
    page->setWindowTitle("qt-" + variant);
    page->resize(1536, 864);
    page->show();
    return app.exec();
}
