#include <gtk/gtk.h>
#include <stdlib.h>
#include <string.h>

static GtkWidget *label_new(const char *text) {
    GtkWidget *l = gtk_label_new(text);
    gtk_widget_set_halign(l, GTK_ALIGN_START);
    return l;
}

static GtkWidget *btn_new(const char *text) {
    return gtk_button_new_with_label(text);
}

static GtkWidget *icon_new(const char *name, int size) {
    GtkWidget *img = gtk_image_new_from_icon_name(name, GTK_ICON_SIZE_LARGE_TOOLBAR);
    gtk_image_set_pixel_size(GTK_IMAGE(img), size);
    gtk_widget_set_halign(img, GTK_ALIGN_START);
    gtk_widget_set_valign(img, GTK_ALIGN_CENTER);
    return img;
}

static GtkWidget *entry_new(const char *text) {
    GtkWidget *e = gtk_entry_new();
    if (text) gtk_entry_set_text(GTK_ENTRY(e), text);
    return e;
}

static GtkWidget *switch_new(gboolean active) {
    GtkWidget *s = gtk_switch_new();
    gtk_switch_set_active(GTK_SWITCH(s), active);
    return s;
}

static GtkWidget *slider_new(double value) {
    GtkWidget *s = gtk_scale_new_with_range(GTK_ORIENTATION_HORIZONTAL, 0, 100, 1);
    gtk_range_set_value(GTK_RANGE(s), value);
    gtk_widget_set_size_request(s, 180, -1);
    return s;
}

static GtkWidget *combo_new(const char *a, const char *b, const char *c) {
    GtkWidget *cb = gtk_combo_box_text_new();
    gtk_combo_box_text_append_text(GTK_COMBO_BOX_TEXT(cb), a);
    gtk_combo_box_text_append_text(GTK_COMBO_BOX_TEXT(cb), b);
    gtk_combo_box_text_append_text(GTK_COMBO_BOX_TEXT(cb), c);
    gtk_combo_box_set_active(GTK_COMBO_BOX(cb), 0);
    return cb;
}

static GtkWidget *row(GtkWidget *a, GtkWidget *b) {
    GtkWidget *box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 10);
    gtk_box_pack_start(GTK_BOX(box), a, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(box), b, TRUE, TRUE, 0);
    return box;
}

static GtkWidget *form_page(void) {
    GtkWidget *grid = gtk_grid_new();
    gtk_grid_set_row_spacing(GTK_GRID(grid), 10);
    gtk_grid_set_column_spacing(GTK_GRID(grid), 18);
    gtk_container_set_border_width(GTK_CONTAINER(grid), 22);

    GtkWidget *title = gtk_label_new("Account Details");
    PangoAttrList *attrs = pango_attr_list_new();
    pango_attr_list_insert(attrs, pango_attr_weight_new(PANGO_WEIGHT_BOLD));
    pango_attr_list_insert(attrs, pango_attr_scale_new(1.6));
    gtk_label_set_attributes(GTK_LABEL(title), attrs);
    pango_attr_list_unref(attrs);
    gtk_widget_set_halign(title, GTK_ALIGN_START);
    gtk_grid_attach(GTK_GRID(grid), title, 0, 0, 4, 1);

    gtk_grid_attach(GTK_GRID(grid), label_new("Display name"), 0, 1, 1, 1);
    gtk_grid_attach(GTK_GRID(grid), entry_new("Desktop User"), 1, 1, 2, 1);
    gtk_grid_attach(GTK_GRID(grid), label_new("Email address"), 0, 2, 1, 1);
    gtk_grid_attach(GTK_GRID(grid), entry_new("user@example.org"), 1, 2, 2, 1);
    gtk_grid_attach(GTK_GRID(grid), label_new("Password"), 0, 3, 1, 1);
    GtkWidget *pw = entry_new("correct-horse-battery");
    gtk_entry_set_visibility(GTK_ENTRY(pw), FALSE);
    gtk_grid_attach(GTK_GRID(grid), pw, 1, 3, 2, 1);

    gtk_grid_attach(GTK_GRID(grid), label_new("Notifications"), 0, 4, 1, 1);
    gtk_grid_attach(GTK_GRID(grid), switch_new(TRUE), 1, 4, 1, 1);
    gtk_grid_attach(GTK_GRID(grid), label_new("Keep me signed in"), 0, 5, 1, 1);
    gtk_grid_attach(GTK_GRID(grid), gtk_check_button_new_with_label("Remember this device"), 1, 5, 2, 1);

    GtkWidget *box_radio = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 16);
    gtk_box_pack_start(GTK_BOX(box_radio), gtk_check_button_new_with_label("Free plan"), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(box_radio), gtk_check_button_new_with_label("Team plan"), TRUE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(box_radio), gtk_check_button_new_with_label("Studio plan"), FALSE, FALSE, 0);
    gtk_grid_attach(GTK_GRID(grid), label_new("Subscription"), 0, 6, 1, 1);
    gtk_grid_attach(GTK_GRID(grid), box_radio, 1, 6, 2, 1);

    gtk_grid_attach(GTK_GRID(grid), label_new("Language"), 0, 7, 1, 1);
    gtk_grid_attach(GTK_GRID(grid), combo_new("English", "Deutsch", "Francais"), 1, 7, 2, 1);
    gtk_grid_attach(GTK_GRID(grid), label_new("Volume"), 0, 8, 1, 1);
    gtk_grid_attach(GTK_GRID(grid), slider_new(64), 1, 8, 2, 1);

    GtkWidget *link = gtk_link_button_new_with_label("https://example.org/help", "Read the setup guide");
    gtk_grid_attach(GTK_GRID(grid), link, 0, 9, 2, 1);
    gtk_grid_attach(GTK_GRID(grid), icon_new("dialog-information-symbolic", 28), 2, 9, 1, 1);

    GtkWidget *box_btn = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 10);
    gtk_box_pack_end(GTK_BOX(box_btn), btn_new("Apply"), FALSE, FALSE, 0);
    gtk_box_pack_end(GTK_BOX(box_btn), btn_new("Cancel"), FALSE, FALSE, 0);
    gtk_box_pack_end(GTK_BOX(box_btn), btn_new("Reset"), FALSE, FALSE, 0);
    gtk_grid_attach(GTK_GRID(grid), box_btn, 0, 10, 3, 1);

    GtkWidget *progress = gtk_progress_bar_new();
    gtk_progress_bar_set_fraction(GTK_PROGRESS_BAR(progress), 0.42);
    gtk_progress_bar_set_text(GTK_PROGRESS_BAR(progress), "Storage used");
    gtk_grid_attach(GTK_GRID(grid), progress, 0, 11, 3, 1);
    return grid;
}

static GtkWidget *settings_page(void) {
    GtkWidget *root = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    GtkWidget *side = gtk_box_new(GTK_ORIENTATION_VERTICAL, 6);
    gtk_container_set_border_width(GTK_CONTAINER(side), 14);
    gtk_widget_set_size_request(side, 240, -1);
    const char *items[] = {"General", "Appearance", "Display", "Sound", "Network", "Privacy", "About"};
    const char *icons[] = {"preferences-system-symbolic", "applications-graphics-symbolic",
                           "video-display-symbolic", "audio-volume-high-symbolic",
                           "network-wireless-symbolic", "security-high-symbolic", "help-about-symbolic"};
    for (int i = 0; i < 7; i++) {
        GtkWidget *box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 10);
        gtk_container_set_border_width(GTK_CONTAINER(box), 6);
        gtk_box_pack_start(GTK_BOX(box), icon_new(icons[i], 20), FALSE, FALSE, 0);
        gtk_box_pack_start(GTK_BOX(box), gtk_label_new(items[i]), FALSE, FALSE, 0);
        gtk_box_pack_start(GTK_BOX(side), box, FALSE, FALSE, 0);
    }
    gtk_box_pack_start(GTK_BOX(root), side, FALSE, FALSE, 0);

    GtkWidget *main = gtk_box_new(GTK_ORIENTATION_VERTICAL, 14);
    gtk_container_set_border_width(GTK_CONTAINER(main), 24);
    GtkWidget *title = gtk_label_new("Appearance");
    gtk_widget_set_halign(title, GTK_ALIGN_START);
    gtk_box_pack_start(GTK_BOX(main), title, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(main), label_new("Accent color"), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(main), combo_new("Blue", "Green", "Purple"), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(main), label_new("Text scale"), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(main), slider_new(35), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(main), gtk_check_button_new_with_label("Dark mode"), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(main), gtk_check_button_new_with_label("Reduce animations"), TRUE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(main), gtk_check_button_new_with_label("High contrast borders"), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(main), switch_new(FALSE), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(main), btn_new("Reset appearance"), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(main), gtk_link_button_new_with_label("https://example.org/docs", "Open documentation"), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(root), main, TRUE, TRUE, 0);
    return root;
}

static GtkWidget *files_page(void) {
    GtkWidget *root = gtk_box_new(GTK_ORIENTATION_VERTICAL, 10);
    gtk_container_set_border_width(GTK_CONTAINER(root), 16);
    GtkWidget *bar = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 8);
    gtk_box_pack_start(GTK_BOX(bar), btn_new("Back"), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(bar), btn_new("Forward"), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(bar), btn_new("Up"), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(bar), entry_new("/home/user/Documents"), TRUE, TRUE, 0);
    gtk_box_pack_start(GTK_BOX(bar), btn_new("Search"), FALSE, FALSE, 0);
    GtkWidget *menu = gtk_menu_button_new();
    gtk_button_set_label(GTK_BUTTON(menu), "Menu");
    gtk_box_pack_start(GTK_BOX(bar), menu, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(root), bar, FALSE, FALSE, 0);

    GtkWidget *places = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 10);
    const char *places_txt[] = {"Home", "Desktop", "Documents", "Downloads", "Music", "Pictures"};
    const char *places_ico[] = {"user-home-symbolic", "user-desktop-symbolic", "folder-documents-symbolic",
                                "folder-download-symbolic", "folder-music-symbolic", "folder-pictures-symbolic"};
    for (int i = 0; i < 6; i++) {
        GtkWidget *b = gtk_button_new();
        GtkWidget *box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 6);
        gtk_box_pack_start(GTK_BOX(box), icon_new(places_ico[i], 18), FALSE, FALSE, 0);
        gtk_box_pack_start(GTK_BOX(box), gtk_label_new(places_txt[i]), FALSE, FALSE, 0);
        gtk_container_add(GTK_CONTAINER(b), box);
        gtk_box_pack_start(GTK_BOX(places), b, FALSE, FALSE, 0);
    }
    gtk_box_pack_start(GTK_BOX(root), places, FALSE, FALSE, 0);

    GtkWidget *list = gtk_list_box_new();
    const char *names[] = {"Reports", "Invoices", "Photos", "Projects", "Notes", "Archive", "Shared"};
    const char *kinds[] = {"folder", "folder", "folder-pictures", "folder-documents", "text-x-generic", "package-x-generic", "folder-remote"};
    for (int i = 0; i < 7; i++) {
        GtkWidget *rowb = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 12);
        gtk_container_set_border_width(GTK_CONTAINER(rowb), 8);
        gtk_box_pack_start(GTK_BOX(rowb), icon_new(kinds[i], 24), FALSE, FALSE, 0);
        gtk_box_pack_start(GTK_BOX(rowb), gtk_label_new(names[i]), FALSE, FALSE, 0);
        gtk_box_pack_start(GTK_BOX(rowb), label_new("2.4 MB"), TRUE, TRUE, 0);
        gtk_container_add(GTK_CONTAINER(list), rowb);
    }
    GtkWidget *scroll = gtk_scrolled_window_new(NULL, NULL);
    gtk_container_add(GTK_CONTAINER(scroll), list);
    gtk_box_pack_start(GTK_BOX(root), scroll, TRUE, TRUE, 0);
    return root;
}

static GtkWidget *dialog_page(void) {
    GtkWidget *box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 12);
    gtk_container_set_border_width(GTK_CONTAINER(box), 22);
    GtkWidget *title = gtk_label_new("Export project");
    gtk_widget_set_halign(title, GTK_ALIGN_START);
    gtk_box_pack_start(GTK_BOX(box), title, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(box), row(label_new("File name"), entry_new("summer-report")), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(box), row(label_new("Format"), combo_new("PDF document", "Web page", "Plain text")), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(box), row(label_new("Quality"), slider_new(80)), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(box), gtk_check_button_new_with_label("Include images"), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(box), gtk_check_button_new_with_label("Include bookmarks"), TRUE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(box), gtk_check_button_new_with_label("Compress output"), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(box), row(label_new("Email results to"), entry_new("user@example.org")), FALSE, FALSE, 0);
    GtkWidget *tabs = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(tabs), label_new("Export summary text"), label_new("Summary"));
    gtk_notebook_append_page(GTK_NOTEBOOK(tabs), label_new("Advanced options panel"), label_new("Advanced"));
    gtk_notebook_set_current_page(GTK_NOTEBOOK(tabs), 0);
    gtk_box_pack_start(GTK_BOX(box), tabs, TRUE, TRUE, 0);
    GtkWidget *buttons = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 10);
    gtk_box_pack_end(GTK_BOX(buttons), btn_new("Export"), FALSE, FALSE, 0);
    gtk_box_pack_end(GTK_BOX(buttons), btn_new("Cancel"), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(box), buttons, FALSE, FALSE, 0);
    return box;
}

int main(int argc, char **argv) {
    const char *variant = argc > 1 ? argv[1] : "form";
    g_set_prgname(variant);
    gtk_init(&argc, &argv);
    GtkWidget *win = gtk_window_new(GTK_WINDOW_TOPLEVEL);
    gtk_window_set_title(GTK_WINDOW(win), variant);
    gtk_window_set_default_size(GTK_WINDOW(win), 1536, 864);
    const char *css_path = getenv("GTK_DEMO_CSS");
    if (css_path) {
        GtkCssProvider *provider = gtk_css_provider_new();
        gtk_css_provider_load_from_path(provider, css_path, NULL);
        gtk_style_context_add_provider_for_screen(gdk_screen_get_default(),
            GTK_STYLE_PROVIDER(provider), GTK_STYLE_PROVIDER_PRIORITY_USER);
        g_object_unref(provider);
    }
    GtkWidget *content;
    if (!strcmp(variant, "settings")) content = settings_page();
    else if (!strcmp(variant, "files")) content = files_page();
    else if (!strcmp(variant, "dialog")) content = dialog_page();
    else content = form_page();
    gtk_container_add(GTK_CONTAINER(win), content);
    g_signal_connect(win, "destroy", G_CALLBACK(gtk_main_quit), NULL);
    gtk_widget_show_all(win);
    gtk_main();
    return 0;
}
