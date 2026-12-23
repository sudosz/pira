/* Linux wait4 helper for benchmark-scan.py when GNU time is unavailable. */
#define _DEFAULT_SOURCE
#include <errno.h>
#include <stdio.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <unistd.h>

int main(int argc, char **argv)
{
    if (argc < 3) {
        fputs("usage: child-usage OUTPUT ABSOLUTE_COMMAND [ARGS...]\n", stderr);
        return 2;
    }
    pid_t pid = fork();
    if (pid < 0) {
        perror("fork");
        return 2;
    }
    if (pid == 0) {
        execv(argv[2], argv + 2);
        perror("execv");
        _exit(127);
    }
    struct rusage usage;
    int status;
    pid_t done;
    do {
        done = wait4(pid, &status, 0, &usage);
    } while (done < 0 && errno == EINTR);
    if (done != pid) {
        perror("wait4");
        return 2;
    }
    FILE *out = fopen(argv[1], "w");
    if (!out) {
        perror("fopen");
        return 2;
    }
    int written = fprintf(out, "%ld %.6f %.6f\n", usage.ru_maxrss,
        usage.ru_utime.tv_sec + (double)usage.ru_utime.tv_usec / 1e6,
        usage.ru_stime.tv_sec + (double)usage.ru_stime.tv_usec / 1e6);
    if (fclose(out) != 0 || written < 0) {
        return 2;
    }
    if (WIFEXITED(status)) {
        return WEXITSTATUS(status);
    }
    return WIFSIGNALED(status) ? 128 + WTERMSIG(status) : 2;
}
