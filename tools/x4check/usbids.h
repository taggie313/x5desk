#include <wchar.h>
#include <wctype.h>
#ifdef _WIN32
#define compare_id _wcsnicmp
#else
#define compare_id wcsncasecmp
#endif
static int hardware(const wchar_t *id,wchar_t *part,size_t cap) {
    if (compare_id(id,L"USB\\",4)) return 0;
    const wchar_t *s=id+4;
    size_t n=wcscspn(s,L"\\");
    if (n==0 || n>=cap) return 0;
    for(size_t i=0;i<n;i++)
        if (!(iswalnum(s[i]) || wcschr(L"_&.-",s[i]))) return 0;
    wmemcpy(part,s,n);
    part[n]=0;
    return 1;
}
static int known(const wchar_t *id) {
    return !compare_id(id,L"USB\\VID_070A&PID_4026",21)
        || !compare_id(id,L"USB\\VID_2E1A",12)
        || !compare_id(id,L"USB\\VID_4255",12);
}
