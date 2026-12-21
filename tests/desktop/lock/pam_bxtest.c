/*
 * A PAM module for the lock screen's session tests: a scripted conversation, so that a test can
 * type a password and a one-time code, read the messages the lock shows, count tries and stand in
 * for a finger, with no account and no real secret.
 *
 * It names no system file and checks no real account. Every behaviour is an argument of the line
 * that loads it:
 *
 *   password=FILE   the expected password is the first line of FILE (a test credential made for the
 * run) code=TEXT       after the password, ask "Code: " with the answer shown, and expect TEXT
 *   info=TEXT       say TEXT (PAM_TEXT_INFO) before the first prompt
 *   error=TEXT      say TEXT (PAM_ERROR_MSG) after a refusal
 *   tries=N         with counter=FILE: after N refusals in a row answer PAM_MAXTRIES instead of
 * PAM_AUTH_ERR counter=FILE    where the refusals are counted finger=FILE     a stand-in for a
 * fingerprint reader: say "Place your finger", wait until FILE exists, and accept
 *
 * It needs no PAM headers: the few declarations below are the ABI of Linux-PAM.
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

struct pam_message {
    int msg_style;
    const char* msg;
};
struct pam_response {
    char* resp;
    int resp_retcode;
};
struct pam_conv {
    int (*conv)(int, const struct pam_message**, struct pam_response**, void*);
    void* appdata_ptr;
};

#define PAM_SUCCESS 0
#define PAM_AUTH_ERR 7
#define PAM_MAXTRIES 11
#define PAM_CONV_ERR 19
#define PAM_CONV 5
#define PAM_PROMPT_ECHO_OFF 1
#define PAM_PROMPT_ECHO_ON 2
#define PAM_ERROR_MSG 3
#define PAM_TEXT_INFO 4

extern int pam_get_item(const void* pamh, int item_type, const void** item);

static const char* option(int argc, const char** argv, const char* name) {
    size_t length = strlen(name);
    for (int i = 0; i < argc; i++) {
        if (strncmp(argv[i], name, length) == 0 && argv[i][length] == '=') {
            return argv[i] + length + 1;
        }
    }
    return NULL;
}

/* Sends one message and, for a prompt, returns what was answered (malloc'd) or NULL when the
 * conversation failed. */
static int say(const void* pamh, int style, const char* text, char** answer) {
    const struct pam_conv* conv = NULL;
    if (pam_get_item(pamh, PAM_CONV, (const void**)&conv) != PAM_SUCCESS || conv == NULL ||
        conv->conv == NULL) {
        return PAM_CONV_ERR;
    }
    struct pam_message message = {style, text};
    const struct pam_message* messages[1] = {&message};
    struct pam_response* responses = NULL;
    int code = conv->conv(1, messages, &responses, conv->appdata_ptr);
    if (code != PAM_SUCCESS) {
        return code;
    }
    if (answer != NULL) {
        *answer = responses != NULL ? responses[0].resp : NULL;
    } else if (responses != NULL) {
        free(responses[0].resp);
    }
    free(responses);
    return PAM_SUCCESS;
}

static int read_line(const char* path, char* into, size_t size) {
    FILE* file = fopen(path, "r");
    if (file == NULL) {
        return -1;
    }
    int ok = fgets(into, (int)size, file) != NULL;
    fclose(file);
    into[strcspn(into, "\r\n")] = 0;
    return ok ? 0 : -1;
}

static int count_refusal(const char* counter, int reset) {
    int count = 0;
    char text[32] = {0};
    if (counter == NULL) {
        return 0;
    }
    if (!reset && read_line(counter, text, sizeof text) == 0) {
        count = atoi(text);
    }
    count = reset ? 0 : count + 1;
    FILE* file = fopen(counter, "w");
    if (file != NULL) {
        fprintf(file, "%d\n", count);
        fclose(file);
    }
    return count;
}

int pam_sm_authenticate(void* pamh, int flags, int argc, const char** argv) {
    (void)flags;
    const char* finger = option(argc, argv, "finger");
    if (finger != NULL) {
        int code = say(pamh, PAM_TEXT_INFO, "Place your finger", NULL);
        if (code != PAM_SUCCESS) {
            return code;
        }
        for (int waited = 0; waited < 300; waited++) {
            if (access(finger, F_OK) == 0) {
                return PAM_SUCCESS;
            }
            usleep(100 * 1000);
        }
        return PAM_AUTH_ERR;
    }

    const char* password_file = option(argc, argv, "password");
    const char* code = option(argc, argv, "code");
    const char* info = option(argc, argv, "info");
    const char* error = option(argc, argv, "error");
    const char* counter = option(argc, argv, "counter");
    const char* tries = option(argc, argv, "tries");
    char expected[256] = {0};
    if (password_file == NULL || read_line(password_file, expected, sizeof expected) != 0) {
        return PAM_AUTH_ERR;
    }
    if (info != NULL && say(pamh, PAM_TEXT_INFO, info, NULL) != PAM_SUCCESS) {
        return PAM_CONV_ERR;
    }
    char* answer = NULL;
    if (say(pamh, PAM_PROMPT_ECHO_OFF, "Password:", &answer) != PAM_SUCCESS || answer == NULL) {
        return PAM_CONV_ERR;
    }
    int good = strcmp(answer, expected) == 0;
    memset(answer, 0, strlen(answer));
    free(answer);
    if (good && code != NULL) {
        answer = NULL;
        if (say(pamh, PAM_PROMPT_ECHO_ON, "Code:", &answer) != PAM_SUCCESS || answer == NULL) {
            return PAM_CONV_ERR;
        }
        good = strcmp(answer, code) == 0;
        free(answer);
    }
    if (good) {
        count_refusal(counter, 1);
        return PAM_SUCCESS;
    }
    if (error != NULL) {
        say(pamh, PAM_ERROR_MSG, error, NULL);
    }
    int refused = count_refusal(counter, 0);
    if (tries != NULL && refused >= atoi(tries)) {
        return PAM_MAXTRIES;
    }
    return PAM_AUTH_ERR;
}

int pam_sm_setcred(void* pamh, int flags, int argc, const char** argv) {
    (void)pamh, (void)flags, (void)argc, (void)argv;
    return PAM_SUCCESS;
}

int pam_sm_acct_mgmt(void* pamh, int flags, int argc, const char** argv) {
    (void)pamh, (void)flags, (void)argc, (void)argv;
    return PAM_SUCCESS;
}
