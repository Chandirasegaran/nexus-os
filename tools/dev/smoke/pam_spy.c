/* A PAM module for the tests: `spy.so FILE LABEL` writes down what the token
 * is at each phase it is asked in, and always says yes. */
#include <security/pam_ext.h>
#include <security/pam_modules.h>
#include <stdio.h>
#include <unistd.h>

static int note(pam_handle_t *handle, const char *phase, int argc, const char **argv) {
    const void *token = NULL;
    if (argc != 2)
        return PAM_AUTH_ERR;
    pam_get_item(handle, PAM_AUTHTOK, &token);
    FILE *file = fopen(argv[0], "a");
    if (!file)
        return PAM_AUTH_ERR;
    char line[2200];
    int n = snprintf(line, sizeof line, "%d %s %s ", getpid(), argv[1], phase);
    const unsigned char *t = token;
    if (!t)
        n += snprintf(line + n, sizeof line - n, "none");
    else
        for (; *t && n < (int)sizeof line - 4; t++)
            n += snprintf(line + n, sizeof line - n, "%02x", *t);
    fprintf(file, "%s\n", line);
    fclose(file);
    return PAM_SUCCESS;
}

int pam_sm_authenticate(pam_handle_t *h, int f, int c, const char **v) { return note(h, "auth", c, v); }
int pam_sm_setcred(pam_handle_t *h, int f, int c, const char **v) { return note(h, "cred", c, v); }
int pam_sm_acct_mgmt(pam_handle_t *h, int f, int c, const char **v) { return note(h, "account", c, v); }
