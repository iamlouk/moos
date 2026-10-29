/* ANSI/VT100 terminal escape sequences, shared by user-space TUI
 * programs (snake, ...). Use the named constants instead of raw hex
 * escapes; printf with them (moosk_printf / moosk_snprintf). */
#ifndef MOOSK_TTY_H
#define MOOSK_TTY_H

#define TTY_ESC "\x1b"

/* cursor + screen */
#define TTY_CURSOR_HOME TTY_ESC "[H"   /* cursor to 1,1 (no clear) */
#define TTY_CLEAR_SCREEN TTY_ESC "[2J" /* clear whole screen */
#define TTY_CLEAR_EOL TTY_ESC "[K"     /* clear to end of line */
#define TTY_CURSOR_HIDE TTY_ESC "[?25l"
#define TTY_CURSOR_SHOW TTY_ESC "[?25h"

/* attributes */
#define TTY_RESET TTY_ESC "[0m"
#define TTY_BOLD TTY_ESC "[1m"
#define TTY_REVERSE TTY_ESC "[7m"

/* foreground colors */
#define TTY_FG_BLACK TTY_ESC "[30m"
#define TTY_FG_RED TTY_ESC "[31m"
#define TTY_FG_GREEN TTY_ESC "[32m"
#define TTY_FG_YELLOW TTY_ESC "[33m"
#define TTY_FG_BLUE TTY_ESC "[34m"
#define TTY_FG_MAGENTA TTY_ESC "[35m"
#define TTY_FG_CYAN TTY_ESC "[36m"
#define TTY_FG_WHITE TTY_ESC "[37m"

/* background colors */
#define TTY_BG_BLACK TTY_ESC "[40m"
#define TTY_BG_RED TTY_ESC "[41m"
#define TTY_BG_GREEN TTY_ESC "[42m"
#define TTY_BG_YELLOW TTY_ESC "[43m"
#define TTY_BG_BLUE TTY_ESC "[44m"
#define TTY_BG_MAGENTA TTY_ESC "[45m"
#define TTY_BG_CYAN TTY_ESC "[46m"
#define TTY_BG_WHITE TTY_ESC "[47m"

#endif /* MOOSK_TTY_H */
