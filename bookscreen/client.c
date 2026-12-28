#include <rfb/rfbclient.h>
#include <stdio.h>
#include <png.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static int updated;
static void finished(rfbClient *c) { (void)c; updated = 1; }

static char *line(void) {
    char *s = NULL;
    size_t n = 0;
    ssize_t len = getline(&s, &n, stdin);
    if (len <= 1 || s[len-1] != '\n') exit(2);
    s[len-1] = 0;
    return s;
}

static rfbCredential *login(rfbClient *c, int type) {
    if (type != rfbCredentialTypeUser || c->authScheme != rfbARD) return NULL;
    rfbCredential *cred = calloc(1, sizeof(*cred));
    if (!cred) exit(1);
    cred->userCredential.username = line();
    cred->userCredential.password = line();
    return cred;
}

static void check(int ok) {
    if (!ok) exit(1);
}

int main(int argc, char **argv) {
    if (argc != 2) return 2;
    alarm(20);
    rfbClient *c = rfbGetClient(8, 3, 4);
    c->sock = atoi(argv[1]);
    c->GetCredential = login;
    c->appData.shareDesktop = TRUE;
    c->appData.encodingsString = "zrle raw";
    c->FinishedFrameBufferUpdate = finished;
    uint32_t scheme = rfbARD;
    SetClientAuthSchemes(c, &scheme, 1);
    check(InitialiseRFBConnection(c));
    check(c->authScheme == rfbARD);
    c->width = c->si.framebufferWidth;
    c->height = c->si.framebufferHeight;
    check(c->width > 0 && c->height > 0 && c->width <= 16384 && c->height <= 16384);
    check(c->MallocFrameBuffer(c));
    c->format.redShift = 0;
    c->format.greenShift = 8;
    c->format.blueShift = 16;
    check(SetFormatAndEncodings(c));
    check(SendFramebufferUpdateRequest(c, 0, 0, c->width, c->height, FALSE));
    while (!updated) check(HandleRFBServerMessage(c));
    printf("%d %d\n", c->width, c->height);
    char *action = line();
    if (!strcmp(action, "shot")) {
        png_image img = {0};
        img.version = PNG_IMAGE_VERSION;
        img.width = c->width;
        img.height = c->height;
        img.format = PNG_FORMAT_RGBA;
        for (size_t i = 3; i < (size_t)c->width*c->height*4; i += 4)
            c->frameBuffer[i] = 255;
        check(png_image_write_to_stdio(&img, stdout, 0, c->frameBuffer, 0, NULL));
    } else if (!strcmp(action, "click")) {
        int x = atoi(line()), y = atoi(line());
        check(x >= 0 && y >= 0 && x < c->width && y < c->height);
        check(SendPointerEvent(c, x, y, 0));
        usleep(50000);
        check(SendPointerEvent(c, x, y, 1));
        usleep(50000);
        check(SendPointerEvent(c, x, y, 0));
    } else if (!strcmp(action, "keys")) {
        int count = atoi(line());
        while (count-- > 0) {
            unsigned key = (unsigned)atoi(line());
            const char *upper = "ABCDEFGHIJKLMNOPQRSTUVWXYZ~!@#$%^&*()_+{}|:\"<>?";
            const char *shift = key < 128 ? strchr(upper, key) : NULL;
            if (shift) {
                check(SendKeyEvent(c, 0xffe1, TRUE));
            }
            check(SendKeyEvent(c, key, TRUE));
            check(SendKeyEvent(c, key, FALSE));
            if (shift) check(SendKeyEvent(c, 0xffe1, FALSE));
            usleep(12000);
        }
    } else check(!strcmp(action, "status"));
    if (strcmp(action, "status") && strcmp(action, "shot")) {
        updated = 0;
        check(SendFramebufferUpdateRequest(c, 0, 0, 1, 1, FALSE));
        while (!updated) check(HandleRFBServerMessage(c));
    }
    fflush(stdout);
    free(c->frameBuffer);
    rfbClientCleanup(c);
}
