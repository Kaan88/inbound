#define _GNU_SOURCE

#include <gdk/gdkx.h>
#include <gtk/gtk.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

enum { TileWidth = 300, TileHeight = 64, MaxPathBytes = 4095 };
enum { IdleSeconds = 30, FocusGraceUsec = 1500000 };

typedef struct {
    const gchar *path;
    gchar *uri;
    struct stat file;
    GtkWidget *window;
    guint idle;
    gint64 shown;
    gboolean was_focused;
    gboolean dragging;
    gboolean ready;
} Tile;

/* The Host closes stdin after one bounded Base64 line. Decoded bytes are the
 * literal UTF-8 Linux path. */
static gchar *read_path(void)
{
    gchar input[4 * ((MaxPathBytes + 2) / 3) + 1];
    gsize length = 0;
    int byte;
    while ((byte = getchar()) != '\n') {
        if (byte == EOF || byte == 0 || length == sizeof(input) - 1)
            return NULL;
        input[length++] = (gchar)byte;
    }
    if (getchar() != EOF || ferror(stdin))
        return NULL;
    input[length] = '\0';

    gsize decoded_length;
    g_autofree guchar *decoded = g_base64_decode(input, &decoded_length);
    g_autofree gchar *encoded = g_base64_encode(decoded, decoded_length);
    if (strcmp(input, encoded) != 0 || decoded_length == 0 || decoded_length > MaxPathBytes ||
        decoded[0] != '/' || !g_utf8_validate((const gchar *)decoded, decoded_length, NULL))
        return NULL;

    return g_strndup((const gchar *)decoded, decoded_length);
}

static gboolean regular_local_file(const gchar *path, struct stat *info)
{
    /* Require the path itself, including all its parents, to resolve without
     * symlinks. No remote URI or alternative spelling reaches the drag source. */
    gchar *resolved = realpath(path, NULL);
    gboolean canonical = resolved != NULL && strcmp(path, resolved) == 0;
    free(resolved);
    if (!canonical || lstat(path, info) != 0 || !S_ISREG(info->st_mode) || info->st_nlink != 1)
        return FALSE;

    g_autoptr(GFile) file = g_file_new_for_path(path);
    g_autoptr(GFileInfo) fs = g_file_query_filesystem_info(
        file, G_FILE_ATTRIBUTE_FILESYSTEM_REMOTE, NULL, NULL);
    return fs != NULL && !g_file_info_get_attribute_boolean(fs, G_FILE_ATTRIBUTE_FILESYSTEM_REMOTE);
}

static gboolean expire(gpointer data)
{
    Tile *tile = data;
    tile->idle = 0;
    gtk_widget_destroy(tile->window);
    return G_SOURCE_REMOVE;
}

static void stop_idle(Tile *tile)
{
    if (tile->idle != 0) {
        g_source_remove(tile->idle);
        tile->idle = 0;
    }
}

static void restart_idle(Tile *tile)
{
    stop_idle(tile);
    if (!tile->dragging)
        tile->idle = g_timeout_add_seconds(IdleSeconds, expire, tile);
}

static gboolean pointer_motion(GtkWidget *widget, GdkEventMotion *event, gpointer data)
{
    (void)widget;
    (void)event;
    restart_idle(data);
    return FALSE;
}

static gboolean focus_changed(GtkWidget *widget, GdkEventFocus *event, gpointer data)
{
    Tile *tile = data;
    if (event->in)
        tile->was_focused = TRUE;
    else if (tile->was_focused && !tile->dragging &&
             g_get_monotonic_time() - tile->shown >= FocusGraceUsec)
        gtk_widget_destroy(widget);
    return FALSE;
}

static gboolean key_pressed(GtkWidget *widget, GdkEventKey *event, gpointer data)
{
    Tile *tile = data;
    /* GTK handles Escape while it owns the drag. Its drag-end signal dismisses the tile. */
    if (event->keyval != GDK_KEY_Escape || tile->dragging)
        return FALSE;
    gtk_widget_destroy(widget);
    return TRUE;
}

static void begin_drag(GtkWidget *source, GdkDragContext *context, gpointer data)
{
    (void)source;
    (void)context;
    Tile *tile = data;
    tile->dragging = TRUE;
    stop_idle(tile);
}

static void provide_file(GtkWidget *widget, GdkDragContext *context,
                         GtkSelectionData *selection, guint info, guint time, gpointer data)
{
    (void)widget;
    (void)context;
    (void)info;
    (void)time;
    Tile *tile = data;
    /* A URI cannot pin the file after handoff. Recheck before offering it. */
    struct stat current;
    if (regular_local_file(tile->path, &current) &&
        current.st_dev == tile->file.st_dev && current.st_ino == tile->file.st_ino) {
        gchar *uris[] = { tile->uri, NULL };
        gtk_selection_data_set_uris(selection, uris);
    }
}

static void end_drag(GtkWidget *source, GdkDragContext *context, gpointer data)
{
    (void)source;
    (void)context;
    Tile *tile = data;
    gtk_widget_destroy(tile->window);
}

static void place_by_pointer(GtkWindow *window)
{
    GdkDisplay *display = gtk_widget_get_display(GTK_WIDGET(window));
    /* Wayland does not expose global pointer coordinates or allow this window
     * to position itself. Let the compositor place an ordinary top-level. */
    if (!GDK_IS_X11_DISPLAY(display))
        return;

    GdkSeat *seat = gdk_display_get_default_seat(display);
    GdkDevice *pointer = seat != NULL ? gdk_seat_get_pointer(seat) : NULL;
    if (pointer == NULL)
        return;

    gint x, y;
    gdk_device_get_position(pointer, NULL, &x, &y);
    GdkMonitor *monitor = gdk_display_get_monitor_at_point(display, x, y);
    if (monitor == NULL)
        return;

    GdkRectangle area;
    gdk_monitor_get_workarea(monitor, &area);
    gtk_window_move(window,
        CLAMP(x - 32, area.x, MAX(area.x, area.x + area.width - TileWidth)),
        CLAMP(y - TileHeight / 2, area.y, MAX(area.y, area.y + area.height - TileHeight)));
}

static gboolean announce_ready(GtkWidget *widget, GdkEvent *event, gpointer data)
{
    (void)widget;
    (void)event;
    Tile *tile = data;
    if (!tile->ready)
        tile->ready = puts("READY") >= 0 && fflush(stdout) == 0;
    return FALSE;
}

static void show_tile(Tile *tile)
{
    GtkWidget *window = gtk_window_new(GTK_WINDOW_TOPLEVEL);
    tile->window = window;
    gtk_window_set_title(GTK_WINDOW(window), "Inbound Download Manager - drag file");
    gtk_window_set_decorated(GTK_WINDOW(window), FALSE);
    gtk_window_set_resizable(GTK_WINDOW(window), FALSE);
    gtk_window_set_skip_taskbar_hint(GTK_WINDOW(window), TRUE);
    gtk_window_set_keep_above(GTK_WINDOW(window), TRUE);
    gtk_window_set_default_size(GTK_WINDOW(window), TileWidth, TileHeight);
    place_by_pointer(GTK_WINDOW(window));

    GtkWidget *source = gtk_event_box_new();
    gtk_container_add(GTK_CONTAINER(window), source);
    gtk_widget_set_name(source, "inbound-file-tile");
    GtkStyleContext *style = gtk_widget_get_style_context(source);
    g_autoptr(GtkCssProvider) css = gtk_css_provider_new();
    gtk_css_provider_load_from_data(css,
        "#inbound-file-tile { background: #202020; color: #f3f3f3; border: 1px solid #3a3a3a; }"
        "#inbound-file-tile:hover { border-color: #4aa3f0; }"
        "#inbound-file-tile .dim-label { color: #b8b8b8; }", -1, NULL);
    gtk_style_context_add_provider(style, GTK_STYLE_PROVIDER(css), GTK_STYLE_PROVIDER_PRIORITY_APPLICATION);

    GtkWidget *row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 12);
    gtk_widget_set_margin_start(row, 14);
    gtk_widget_set_margin_end(row, 12);
    gtk_widget_set_valign(row, GTK_ALIGN_CENTER);
    gtk_container_add(GTK_CONTAINER(source), row);

    g_autofree gchar *name = g_path_get_basename(tile->path);
    g_autofree gchar *type = g_content_type_guess(name, NULL, 0, NULL);
    g_autoptr(GIcon) icon = g_content_type_get_icon(type);
    GtkWidget *image = gtk_image_new_from_gicon(icon, GTK_ICON_SIZE_DND);
    gtk_box_pack_start(GTK_BOX(row), image, FALSE, FALSE, 0);

    GtkWidget *text = gtk_box_new(GTK_ORIENTATION_VERTICAL, 3);
    gtk_box_pack_start(GTK_BOX(row), text, TRUE, TRUE, 0);
    GtkWidget *filename = gtk_label_new(name);
    gtk_label_set_xalign(GTK_LABEL(filename), 0);
    gtk_label_set_ellipsize(GTK_LABEL(filename), PANGO_ELLIPSIZE_END);
    gtk_label_set_single_line_mode(GTK_LABEL(filename), TRUE);
    gtk_box_pack_start(GTK_BOX(text), filename, FALSE, FALSE, 0);
    GtkWidget *hint = gtk_label_new("Drag to a folder or app");
    gtk_label_set_xalign(GTK_LABEL(hint), 0);
    gtk_style_context_add_class(gtk_widget_get_style_context(hint), GTK_STYLE_CLASS_DIM_LABEL);
    gtk_box_pack_start(GTK_BOX(text), hint, FALSE, FALSE, 0);

    GtkTargetEntry targets[] = { { "text/uri-list", 0, 0 } };
    /* Moving the file would invalidate the completed download in the Host. */
    gtk_drag_source_set(source, GDK_BUTTON1_MASK, targets, G_N_ELEMENTS(targets), GDK_ACTION_COPY);
    gtk_drag_source_set_icon_gicon(source, icon);
    g_signal_connect(source, "drag-begin", G_CALLBACK(begin_drag), tile);
    g_signal_connect(source, "drag-data-get", G_CALLBACK(provide_file), tile);
    g_signal_connect(source, "drag-end", G_CALLBACK(end_drag), tile);
    gtk_widget_add_events(source, GDK_POINTER_MOTION_MASK);
    g_signal_connect(source, "motion-notify-event", G_CALLBACK(pointer_motion), tile);
    g_signal_connect(window, "focus-in-event", G_CALLBACK(focus_changed), tile);
    g_signal_connect(window, "focus-out-event", G_CALLBACK(focus_changed), tile);
    g_signal_connect(window, "key-press-event", G_CALLBACK(key_pressed), tile);
    g_signal_connect(window, "map-event", G_CALLBACK(announce_ready), tile);
    g_signal_connect(window, "destroy", G_CALLBACK(gtk_main_quit), NULL);

    tile->shown = g_get_monotonic_time();
    restart_idle(tile);
    gtk_widget_show_all(window);
    gtk_window_present(GTK_WINDOW(window));
}

int main(int argc, char **argv)
{
    if (argc == 2 && strcmp(argv[1], "--probe") == 0)
        return gtk_init_check(NULL, NULL) ? EXIT_SUCCESS : EXIT_FAILURE;
    if (argc != 1)
        return EXIT_FAILURE;

    g_autofree gchar *path = read_path();
    Tile tile = { .path = path };
    if (path == NULL || !regular_local_file(path, &tile.file)) {
        fputs("Invalid drag file request.\n", stderr);
        return EXIT_FAILURE;
    }
    if (!gtk_init_check(NULL, NULL)) {
        fputs("GTK could not open a desktop display.\n", stderr);
        return EXIT_FAILURE;
    }

    g_autofree gchar *uri = g_filename_to_uri(path, NULL, NULL);
    if (uri == NULL)
        return EXIT_FAILURE;
    tile.uri = uri;

    show_tile(&tile);
    gtk_main();
    stop_idle(&tile);
    return tile.ready ? EXIT_SUCCESS : EXIT_FAILURE;
}
