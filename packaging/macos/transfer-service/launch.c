#include "launch.h"

#include <errno.h>
#include <fcntl.h>
#include <spawn.h>
#include <string.h>

extern char **environ;

int pira_spawn_review(const char *desktop, const char *const *files, size_t count, pid_t *child) {
    if (desktop == NULL || desktop[0] != '/' || files == NULL || count == 0 ||
        count > PIRA_MAX_FINDER_FILES || child == NULL) {
        return EINVAL;
    }

    char *args[2 + PIRA_MAX_FINDER_FILES + 1] = {(char *)desktop, "--transfer"};
    size_t bytes = strlen(desktop) + sizeof("--transfer") + 1;
    for (size_t i = 0; i < count; i++) {
        if (files[i] == NULL || files[i][0] != '/') {
            return EINVAL; /* In particular, a file cannot become a bare option. */
        }
        size_t length = strlen(files[i]) + 1;
        if (length > 65536 || bytes > 65536 - length) {
            return E2BIG;
        }
        bytes += length;
        args[i + 2] = (char *)files[i];
    }

    posix_spawn_file_actions_t actions;
    int result = posix_spawn_file_actions_init(&actions);
    if (result != 0) {
        return result;
    }

    /* The service has no terminal. Keep selected-path errors off system logs. */
    for (int fd = 0; fd < 3 && result == 0; fd++) {
        result = posix_spawn_file_actions_addopen(
            &actions, fd, "/dev/null", fd == 0 ? O_RDONLY : O_WRONLY, 0);
    }
    if (result == 0) {
        /* The exact configured absolute executable is used; never search PATH. */
        result = posix_spawn(child, desktop, &actions, NULL, args, environ);
    }
    posix_spawn_file_actions_destroy(&actions);
    return result;
}
