#define _GNU_SOURCE
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <unistd.h>

// $SYNC_ERROR: what every sync of a file answers.
int fsync(int fd) {
    const char *error = getenv("SYNC_ERROR");
    if (error) {
        errno = atoi(error);
        return -1;
    }
    return syscall(SYS_fsync, fd);
}

// $PAUSE_AT: the end of the path of the file whose copy waits, its content written,
// from the moment "$PAUSE_FLAG.reached" appears until "$PAUSE_FLAG.go" does.
int fchmod(int fd, mode_t mode) {
    const char *at = getenv("PAUSE_AT"), *flag = getenv("PAUSE_FLAG");
    char link[64], path[4096] = "", name[4096];
    snprintf(link, sizeof link, "/proc/self/fd/%d", fd);
    ssize_t length = readlink(link, path, sizeof path - 1);
    if (at && flag && length >= (ssize_t)strlen(at) && !strcmp(path + length - strlen(at), at)) {
        snprintf(name, sizeof name, "%s.reached", flag);
        FILE *reached = fopen(name, "w");
        if (reached) fclose(reached);
        snprintf(name, sizeof name, "%s.go", flag);
        while (access(name, F_OK)) usleep(1000);
    }
    return syscall(SYS_fchmod, fd, mode);
}
