#include <assert.h>
#include <stdio.h>
#include "driver_state.h"
int main(void) {
    const wchar_t *storage=L"USB\\VID_070A&PID_4026\\redacted";
    const wchar_t *control=L"USB\\VID_2E1A&PID_0002\\redacted";
    assert(known(storage) && kind(storage)==1 && kind(control)==2);
    assert(kind(L"USB\\VID_2e1a&PID_0002\\x")==2);
    assert(!kind(L"USB\\VID_2E1A&PID_0002&MI_00\\x"));
    assert(!kind(L"USB\\VID_2E1A&PID_00020\\x"));
    History h={0};
    // Tom's v3 timeline (milliseconds from Start).
    assert(observe(&h,0,0,0,1,0,L"",0,1)==WAIT_USB);
    unsigned present[]={14656,22000,37656},gone[]={18921,31968,39484};
    for(int i=0;i<3;i++) {
        assert(observe(&h,present[i],1,0,1,0,L"USBSTOR",1,0)==DISK);
        assert(observe(&h,gone[i],0,0,1,0,L"",0,0)==WAIT_USB);
    }
    History before=h;
    assert(observe(&h,41312,0,1,1,28,L"",0,0)==NO_DRIVER);
    assert(observe(&h,46000,0,0,1,0,L"",0,0)==RETURNED);
    assert(observe(&h,50000,1,0,1,0,L"USBSTOR",1,0)==RETURNED);
    assert(observe(&h,51000,0,1,1,28,L"",0,0)==NO_DRIVER);
    assert(observe(&h,66000,0,1,1,0,L"WinUSB",0,0)==HOLD);
    assert(observe(&h,67000,0,1,1,0,L"WINUSB",1,0)==ACTIVE_WINUSB);
    h=(History){0};
    assert(observe(&h,0,0,1,1,28,L"",0,0)==HOLD);
    h=before;
    assert(observe(&h,42000,0,1,1,28,L"Other",0,0)==HOLD);
    assert(observe(&h,42000,0,1,0,28,L"",0,0)==HOLD);
    assert(observe(&h,42000,0,1,1,10,L"",0,0)==HOLD);
    assert(observe(&h,42000,0,2,1,28,L"",0,0)==HOLD);
    assert(observe(&h,42001,0,1,1,28,L"",0,0)==HOLD);
    puts("v3 timing, fallback, driver transition and refusal checks passed");
}
