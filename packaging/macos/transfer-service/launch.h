#ifndef PIRA_TRANSFER_LAUNCH_H
#define PIRA_TRANSFER_LAUNCH_H

#include <stddef.h>
#include <sys/types.h>

#define PIRA_MAX_FINDER_FILES 64

/* Start the review window, never pass a destination or an execute flag.
 * Success means only that the process was launched. The caller reaps child.
 */
int pira_spawn_review(const char *desktop, const char *const *files, size_t count, pid_t *child);

#endif
