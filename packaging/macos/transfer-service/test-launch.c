#include "launch.h"

#include <assert.h>
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <sys/wait.h>

static const char *const selection[] = {
    "/tmp/فایل با فاصله & $(literal).txt",
    "/tmp/--looks-like-a-flag'with\nnewline",
    "/tmp/literal;quote\"`mark",
};

int main(int argc, char *argv[]) {
    if (argc > 2) {
        /* The helper was launched by posix_spawn exactly as Pira would be. */
        return argc == 5 && strcmp(argv[1], "--transfer") == 0 &&
            strcmp(argv[2], selection[0]) == 0 &&
            strcmp(argv[3], selection[1]) == 0 &&
            strcmp(argv[4], selection[2]) == 0 ? 0 : 1;
    }
    assert(argc == 2);
    pid_t child;
    const char *const bad[] = {"--destination", "/tmp/file"};
    assert(pira_spawn_review(argv[1], bad, 2, &child) == EINVAL);
    assert(pira_spawn_review(argv[1], selection, 0, &child) == EINVAL);
    assert(pira_spawn_review(argv[1], selection, 65, &child) == EINVAL);
    assert(pira_spawn_review("not-absolute", selection, 3, &child) == EINVAL);
    assert(pira_spawn_review(argv[1], selection, 3, &child) == 0);
    int status;
    assert(waitpid(child, &status, 0) == child);
    assert(WIFEXITED(status) && WEXITSTATUS(status) == 0);
    puts("Finder-style argv remains byte-exact, including spaces, Unicode and shell characters.");
    return 0;
}
