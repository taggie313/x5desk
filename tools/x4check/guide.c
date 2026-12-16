#define _WIN32_WINNT 0x0A00
#define WINVER 0x0A00
#define _UNICODE
#include <windows.h>
#include <setupapi.h>
#include <cfgmgr32.h>
#include <cfg.h>
#include <shellapi.h>
#include <stdio.h>
#include <share.h>
#include <wchar.h>
#include <strsafe.h>

static WCHAR home[MAX_PATH], folder[MAX_PATH], report[MAX_PATH];
static HANDLE worker;
static ULONGLONG started;
static int phase;
static BOOL result;
enum { START = 101, OPEN, VIEW, TITLE, BODY, STATUS, HELP_DRIVER, WEBSITE };

static void message(HWND w, LPCWSTR title, LPCWSTR body, LPCWSTR status) {
    SetDlgItemTextW(w, TITLE, title);
    SetDlgItemTextW(w, BODY, body);
    SetDlgItemTextW(w, STATUS, status);
}

#include "usbwatch.h"

static BOOL start(HWND w) {
    SYSTEMTIME t; GetLocalTime(&t);
    WCHAR exe[MAX_PATH], base[MAX_PATH];
    if (FAILED(StringCchPrintfW(exe,MAX_PATH,L"%ls\\Support\\x4check.exe",home)) ||
        FAILED(StringCchPrintfW(base,MAX_PATH,L"%ls\\Reports",home)) ||
        FAILED(StringCchPrintfW(folder,MAX_PATH,L"%ls\\%04u-%02u-%02u_%02u%02u%02u-%03u",
            base,t.wYear,t.wMonth,t.wDay,t.wHour,t.wMinute,t.wSecond,t.wMilliseconds)) ||
        wcslen(folder)>210 || GetFileAttributesW(exe)==INVALID_FILE_ATTRIBUTES) return FALSE;
    if (!CreateDirectoryW(base,NULL) && GetLastError()!=ERROR_ALREADY_EXISTS) return FALSE;
    if (!CreateDirectoryW(folder,NULL)) return FALSE;
    STARTUPINFOW si={.cb=sizeof(si)};
    PROCESS_INFORMATION pi={0};
    WCHAR cmd[]=L"x4check.exe --read";
    if (!beginTrace()) return FALSE;
    if (!SetTimer(w,1,200,NULL)) { endTrace(); return FALSE; }
    if (!CreateProcessW(exe,cmd,NULL,NULL,FALSE,CREATE_NO_WINDOW,NULL,folder,&si,&pi)) {
        endTrace();
        KillTimer(w,1);
        return FALSE;
    }
    worker=pi.hProcess;
    CloseHandle(pi.hThread);

    report[0]=0;
    phase=0;
    EnableWindow(GetDlgItem(w,START),FALSE);
    EnableWindow(GetDlgItem(w,OPEN),FALSE);
    EnableWindow(GetDlgItem(w,VIEW),FALSE);
    message(w,L"Starting the listener...",L"Keep the X4 powered on and unplugged for now.",
              L"Wait for the connection instructions.");
    return TRUE;
}

static void inspect(void) {
    if (!report[0]) {
        WCHAR mask[MAX_PATH];
        WIN32_FIND_DATAW fd;
        StringCchPrintfW(mask,MAX_PATH,L"%ls\\X4-report-*.jsonl",folder);
        HANDLE h=FindFirstFileW(mask,&fd);
        if (h==INVALID_HANDLE_VALUE) return;
        FindClose(h);
        if ((fd.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) ||
            FAILED(StringCchPrintfW(report,MAX_PATH,L"%ls\\%ls",folder,fd.cFileName))) {
            report[0]=0;
            return;
        }
    }
    FILE *f=_wfsopen(report,L"rb",_SH_DENYNO);
    if (!f) return;
    char buf[8192];
    size_t n=fread(buf,1,sizeof(buf)-1,f);
    fclose(f);
    buf[n]=0;
    if (strstr(buf,"\"stage\":\"USB sync\"")) phase=2;
    else if (strstr(buf,"\"suite\":")) phase=1;
}

static void tick(HWND w) {
    pollUsb();
    DWORD elapsed=(DWORD)((GetTickCount64()-started)/1000);
    if (phase<2) inspect();
    if (WaitForSingleObject(worker,0)==WAIT_TIMEOUT) {
        if (phase==1) {
            WCHAR status[128];
            StringCchPrintfW(status,128,L"Listening for the X4   |   About %lu seconds left",elapsed<120?120-elapsed:0UL);
            switch(history.state) {
            case NO_DRIVER:
                message(w,L"2 of 3     Missing driver (Code 28)",
                    L"Windows sees 2E1A:0002 with no driver. Check the X4 name and both IDs in Zadig. Read WinUSB instructions first.\r\n\r\nIf the device disappears, stop. Never replace an existing driver.",status);
                break;
            case ACTIVE_WINUSB:
                message(w,L"2 of 3     WinUSB is running",
                    L"Keep USB connected. Checking for an X4 product name and control interface. No need to install a driver.",status);
                break;
            case DISK:
                message(w,L"2 of 3     X4 storage detected",
                    L"On the X4, tap Control with Android once. Leave the storage driver alone. Wait for the guide to update.",status);
                break;
            case RETURNED:
                message(w,L"2 of 3     Control device no longer visible",
                    L"Stop any driver selection. If installation is already running, let it finish. If the camera returned to its USB menu, select Control with Android again.",status);
                break;
            case HOLD:
                message(w,L"2 of 3     Do not install a driver",
                    L"Waiting for a clear device and driver state. If this persists, let the timer finish and send the report. Begin each test with all cameras unplugged.",status);
                break;
            default:
                message(w,L"2 of 3     Connect the X4 now",
                    L"Plug in the X4 with a USB data cable. Tap Control with Android on the camera. If it is switching, keep the cable connected and wait.",status);
            }
        } else if (phase==2) {
            message(w,L"2 of 3     X4 detected",
                L"Leave USB connected. The check is reading camera information. This can take a few minutes.\r\n\r\nYou don't need to press any buttons on the camera.",
                L"Checking communication and available settings...");
        }
        return;
    }
    KillTimer(w,1);
    endTrace();
    DWORD code=1;
    result=GetExitCodeProcess(worker,&code) && code==0;
    CloseHandle(worker);
    worker=NULL;
    inspect();
    WCHAR dest[MAX_PATH];
    StringCchPrintfW(dest,MAX_PATH,L"%ls\\X4-v4.txt",folder);
    BOOL copy=report[0] && CopyFileW(report,dest,TRUE);
    FILE *out=copy ? _wfopen(dest,L"ab") : _wfopen(dest,L"wb");
    BOOL saved=FALSE;
    if (out) {
        fprintf(out,"\r\nWindows X4 guide v4   |   Exit code %lu\r\n",code);
        if (!appendTrace(out)) { failed=TRUE; fputs("Windows USB details incomplete.\r\n",out); }
        saved=!ferror(out);
        if (fclose(out)) saved=FALSE;
    }
    if (saved) StringCchCopyW(report,MAX_PATH,dest);
    message(w,result && copy ? L"3 of 3     Check complete" : L"3 of 3     Diagnostic run finished",
        saved && copy && !failed ?
        L"Let any driver installation finish before unplugging. Review X4-v4.txt and send it to Josh. If setup finished after the timer, unplug and run Start again." :
        L"Wait for any installation to finish before unplugging. Open the folder and send Josh any report files, plus the wording on the camera. If the folder is empty, send a screenshot of this window.",
        saved ? L"Saved on this PC. Nothing has been sent." : L"Could not save the combined report. Check the folder.");
    SetDlgItemTextW(w,START,L"Start again");
    EnableWindow(GetDlgItem(w,START),TRUE);
    EnableWindow(GetDlgItem(w,OPEN),TRUE);
    EnableWindow(GetDlgItem(w,VIEW),saved);
    SendMessageW(w,WM_NEXTDLGCTL,(WPARAM)GetDlgItem(w,OPEN),TRUE);
}

static INT_PTR CALLBACK guide(HWND w, UINT msg, WPARAM wp, LPARAM lp) {
    (void)lp;
    switch(msg) {
    case WM_INITDIALOG:
        message(w,L"1 of 3     Get the X4 ready",
            L"Close camera apps. Turn on one X4 and stop any recording. Have a USB data cable ready, but leave it unplugged.\r\n\r\nClick Start read-only check first. Wait for this window to tell you when to connect.",
            L"Read WinUSB instructions before starting. No automatic installs.");
        return TRUE;
    case WM_TIMER: if (worker) tick(w); return TRUE;
    case WM_COMMAND:
        if (LOWORD(wp)==HELP_DRIVER || LOWORD(wp)==WEBSITE) {
            WCHAR path[MAX_PATH];
            if (FAILED(StringCchPrintfW(path,MAX_PATH,L"%ls\\Read Me.txt",home))) return TRUE;
            LPCWSTR dest=LOWORD(wp)==WEBSITE?L"https://zadig.akeo.ie/":path;
            if ((INT_PTR)ShellExecuteW(w,L"open",dest,NULL,NULL,SW_SHOWNORMAL)<=32)
                MessageBoxW(w,L"Open Read Me.txt in the extracted kit.",L"Driver guide",MB_OK);
            return TRUE;
        }
        if (LOWORD(wp)==START) {
            if (!worker && !start(w)) MessageBoxW(w,
                L"Extract the entire ZIP to a short, writable folder such as Desktop. Keep Support next to the guide. If Windows blocks the app, stop and tell Josh what it says.",
                L"Could not start the check",MB_ICONWARNING);
            return TRUE;
        }
        if (LOWORD(wp)==OPEN || LOWORD(wp)==VIEW) {
            if ((INT_PTR)ShellExecuteW(w,L"open",LOWORD(wp)==VIEW?report:folder,NULL,NULL,SW_SHOWNORMAL)<=32)
                MessageBoxW(w,L"Open the newest folder inside Reports and review the text file in Notepad.",L"Reports",MB_OK);
            return TRUE;
        }
        if (LOWORD(wp)!=IDCANCEL) return FALSE;
        // fall through
    case WM_CLOSE:
        if (worker) MessageBoxW(w,L"Wait for the check to finish. If the camera stops responding, unplug USB.",L"Check running",MB_OK);
        else EndDialog(w,0);
        return TRUE;
    }
    return FALSE;
}

int WINAPI wWinMain(HINSTANCE app,HINSTANCE prev,LPWSTR args,int show) {
    (void)prev; (void)args; (void)show;
    SetProcessDPIAware();
    DWORD n=GetModuleFileNameW(NULL,home,MAX_PATH);
    if (!n || n>=MAX_PATH || !wcsrchr(home,L'\\')) return 1;
    *wcsrchr(home,L'\\')=0;
    return DialogBoxParamW(app,MAKEINTRESOURCEW(1),NULL,guide,0)==-1;
}

