// Credential helper for `devfence gw --upstream-auth-helper` (spec/gw.md), auth type
// kerberos. Prints "Negotiate <base64 SPNEGO token>" for the service HTTP@<proxy host>,
// using the Kerberos ticket of the logged-in user (kinit, or the macOS Kerberos SSO
// extension).
//
// Build:  cc -O2 -Wall -o negotiate negotiate.c -framework GSS     (or: just build-helpers)
// Usage:  negotiate kerberos <proxy host>:<port>
#include <GSS/GSS.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void fail(const char *what, OM_uint32 major, OM_uint32 minor) {
    fprintf(stderr, "negotiate helper: %s", what);
    OM_uint32 codes[2] = {major, minor};
    int types[2] = {GSS_C_GSS_CODE, GSS_C_MECH_CODE};
    for (int i = 0; i < 2; i++) {
        OM_uint32 ignored, context = 0;
        gss_buffer_desc text = GSS_C_EMPTY_BUFFER;
        if (gss_display_status(&ignored, codes[i], types[i], GSS_C_NO_OID, &context, &text) == GSS_S_COMPLETE) {
            fprintf(stderr, ": %.*s", (int)text.length, (char *)text.value);
            gss_release_buffer(&ignored, &text);
        }
    }
    fputc('\n', stderr);
    exit(1);
}

int main(int argc, char **argv) {
    if (argc != 3 || strcmp(argv[1], "kerberos") != 0) {
        fprintf(stderr, "usage: negotiate kerberos <proxy host>:<port>\n");
        return 2;
    }
    char service[300];
    const char *colon = strrchr(argv[2], ':');
    size_t host_length = colon ? (size_t)(colon - argv[2]) : strlen(argv[2]);
    if (host_length == 0 || host_length > 253) {
        fprintf(stderr, "negotiate helper: bad proxy host\n");
        return 2;
    }
    int length = snprintf(service, sizeof service, "HTTP@%.*s", (int)host_length, argv[2]);

    OM_uint32 major, minor;
    gss_buffer_desc name_text = {(size_t)length, service};
    gss_name_t name = GSS_C_NO_NAME;
    major = gss_import_name(&minor, &name_text, GSS_C_NT_HOSTBASED_SERVICE, &name);
    if (GSS_ERROR(major)) fail("cannot use the service name", major, minor);

    gss_ctx_id_t context = GSS_C_NO_CONTEXT;
    gss_buffer_desc token = GSS_C_EMPTY_BUFFER;
    major = gss_init_sec_context(&minor, GSS_C_NO_CREDENTIAL, &context, name, GSS_SPNEGO_MECHANISM, 0, 0,
                                 GSS_C_NO_CHANNEL_BINDINGS, GSS_C_NO_BUFFER, NULL, &token, NULL, NULL);
    if (GSS_ERROR(major)) fail("no token (is there a Kerberos ticket? try klist)", major, minor);
    if (token.length == 0) fail("empty token", major, minor);

    static const char alphabet[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    const unsigned char *in = token.value;
    fputs("Negotiate ", stdout);
    for (size_t i = 0; i < token.length; i += 3) {
        unsigned long chunk = (unsigned long)in[i] << 16;
        if (i + 1 < token.length) chunk |= (unsigned long)in[i + 1] << 8;
        if (i + 2 < token.length) chunk |= in[i + 2];
        putchar(alphabet[chunk >> 18 & 63]);
        putchar(alphabet[chunk >> 12 & 63]);
        putchar(i + 1 < token.length ? alphabet[chunk >> 6 & 63] : '=');
        putchar(i + 2 < token.length ? alphabet[chunk & 63] : '=');
    }
    putchar('\n');
    return 0;
}
