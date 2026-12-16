// Portable policy for the Windows guide. Never change a driver from the guide.
#include "usbids.h"
enum Binding { WAIT_USB, DISK, NO_DRIVER, ACTIVE_WINUSB, HOLD, RETURNED };
typedef struct {
    int saw_disk, saw_missing, blocked;
    unsigned long long gone_at;
    enum Binding state;
} History;

static int equal_id(const wchar_t *a,const wchar_t *b) {
    return wcslen(a)==wcslen(b) && compare_id(a,b,wcslen(b))==0;
}
static int kind(const wchar_t *id) {
    wchar_t part[256];
    if (!hardware(id,part,256)) return 0;
    if (equal_id(part,L"VID_070A&PID_4026")) return 1;
    if (equal_id(part,L"VID_2E1A&PID_0002")) return 2;
    return 0;
}
static enum Binding observe(History *h,unsigned long long ms,int disks,int controls,
    int queried,unsigned long problem,const wchar_t *svc,int started_ok,int baseline) {
    if (baseline && (disks || controls)) h->blocked=1;
    if (disks>1 || controls>1) h->blocked=1;
    if (h->blocked || (disks && controls)) return h->state=HOLD;
    if (disks) {
        h->saw_disk=1; h->gone_at=0;
        return h->state=h->saw_missing?RETURNED:DISK;
    }
    if (h->saw_disk && !h->gone_at) h->gone_at=ms;
    if (!controls) return h->state=h->saw_missing?RETURNED:WAIT_USB;
    if (!queried) return h->state=HOLD;
    if (!problem && started_ok && equal_id(svc,L"WinUSB")) return h->state=ACTIVE_WINUSB;
    if (h->saw_disk && h->gone_at && ms-h->gone_at<=30000 &&
        problem==28 && !svc[0]) {
        h->saw_missing=1;
        return h->state=NO_DRIVER;
    }
    return h->state=HOLD;
}
