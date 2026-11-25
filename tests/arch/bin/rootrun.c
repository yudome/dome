#include <unistd.h>
#include <stdio.h>
int main(int argc, char **argv) {
    if (argc < 2) { fprintf(stderr, "usage: rootrun cmd...\n"); return 2; }
    if (setgid(0) != 0 || setuid(0) != 0) { perror("rootrun"); return 1; }
    execvp(argv[1], argv + 1);
    perror("rootrun");
    return 127;
}
