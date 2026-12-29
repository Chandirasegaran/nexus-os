// Loaded into a program by leave.sh. When libwayland closes the display while
// our "exchange" thread still listens on it, the program ends with an abort:
// a read of freed memory otherwise shows only now and then.
#define _GNU_SOURCE
#include <dirent.h>
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/syscall.h>
#include <unistd.h>

static int listening(void) {
    DIR *tasks = opendir("/proc/self/task");
    if (!tasks) return 0;
    int found = 0;
    for (struct dirent *t; (t = readdir(tasks));) {
        char path[300], name[32] = "";
        snprintf(path, sizeof path, "/proc/self/task/%s/comm", t->d_name);
        FILE *f = fopen(path, "r");
        if (!f) continue;
        if (fgets(name, sizeof name, f) && !strcmp(name, "exchange\n")) found = 1;
        fclose(f);
    }
    closedir(tasks);
    return found;
}

int close(int fd) {
    Dl_info from;
    int domain = 0;
    socklen_t size = sizeof domain;
    if (dladdr(__builtin_return_address(0), &from) && from.dli_fname
        && strstr(from.dli_fname, "libwayland-client")
        && !getsockopt(fd, SOL_SOCKET, SO_DOMAIN, &domain, &size) && domain == AF_UNIX) {
        // A thread that was joined stays listed for a moment: only one that is
        // still there a little later listens.
        int bad = listening();
        for (int i = 0; bad && i < 20; i++) {
            usleep(5000);
            bad = listening();
        }
        fprintf(stderr, "display closed, %s\n", bad ? "STILL LISTENING" : "nobody listens");
        if (bad) abort();
    }
    return syscall(SYS_close, fd);
}
