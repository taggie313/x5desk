// GUI thread owns SetupAPI snapshots. The CM callback only queues short events.
#include <stddef.h>
#include <wctype.h>
#define LIMIT 512
typedef struct {
    WCHAR id[512], service[128], cls[128];
    ULONG status,problem,query;
    BOOL seen, track;
} Node;
typedef struct { ULONGLONG time; CM_NOTIFY_ACTION action; WCHAR id[512]; } Notice;
static Node nodes[LIMIT];
static Notice pending[LIMIT];
static unsigned queued, dropped, scans;
static SRWLOCK guard=SRWLOCK_INIT;
static HCMNOTIFICATION subscription;
static FILE *timeline;
static WCHAR tracePath[MAX_PATH];
static BOOL failed;

// Never write the instance-specific suffix, which may contain a serial number.
#include "driver_state.h"
static History history;
static DWORD CALLBACK notifyUsb(HCMNOTIFICATION h,PVOID ctx,CM_NOTIFY_ACTION act,
                               PCM_NOTIFY_EVENT_DATA data,DWORD size) {
    (void)h;(void)ctx;
    size_t off=offsetof(CM_NOTIFY_EVENT_DATA,u.DeviceInstance.InstanceId);
    if (!data || size<=off || data->FilterType!=CM_NOTIFY_FILTER_TYPE_DEVICEINSTANCE)
        return ERROR_SUCCESS;
    const WCHAR *id=data->u.DeviceInstance.InstanceId;
    size_t limit=(size-off)/sizeof(WCHAR);
    if (limit<5 || !wmemchr(id,0,limit) || _wcsnicmp(id,L"USB\\",4)) return ERROR_SUCCESS;
    AcquireSRWLockExclusive(&guard);
    if (queued<LIMIT && SUCCEEDED(StringCchCopyW(pending[queued].id,512,id))) {
        pending[queued].time=GetTickCount64()-started;
        pending[queued++].action=act;
    } else dropped++;
    ReleaseSRWLockExclusive(&guard);
    return ERROR_SUCCESS;
}
static void line(ULONGLONG time,const char *action,const WCHAR *id,const Node *d) {
    WCHAR hw[256];
    if (!hardware(id,hw,256)) return;
    fprintf(timeline,"%llu ms  %-12s %ls %s",time,action,hw,known(id)?"known-family":"unverified");
    if (d) fprintf(timeline," class=%ls service=%ls query=%lu status=0x%08lx problem=%lu",
        d->cls[0]?d->cls:L"-",d->service[0]?d->service:L"-",d->query,d->status,d->problem);
    fputs("\r\n",timeline);
}
static void drain(void) {
    AcquireSRWLockExclusive(&guard);
    for(unsigned i=0;i<queued;i++) {
        Notice *n=&pending[i];
        line(n->time,n->action==CM_NOTIFY_ACTION_DEVICEINSTANCEENUMERATED?"enumerated":
            n->action==CM_NOTIFY_ACTION_DEVICEINSTANCESTARTED?"started":
            n->action==CM_NOTIFY_ACTION_DEVICEINSTANCEREMOVED?"removed":"changed",n->id,NULL);
    }
    queued=0;
    ReleaseSRWLockExclusive(&guard);
}
static void prop(HDEVINFO set, SP_DEVINFO_DATA *d,DWORD key,WCHAR *value) {
    DWORD type=0;
    if(!SetupDiGetDeviceRegistryPropertyW(set,d,key,&type,(BYTE*)value,128*sizeof(WCHAR),NULL)
       || type!=REG_SZ) value[0]=0;
    value[127]=0;
}
static void pollUsb(void) {
    if (!timeline) return;
    drain();
    history.state=HOLD;
    HDEVINFO set=SetupDiGetClassDevsW(NULL,L"USB",NULL,DIGCF_PRESENT|DIGCF_ALLCLASSES);
    if (set==INVALID_HANDLE_VALUE) { failed=TRUE; return; }
    int disks=0, controls=0;
    Node control={0};
    for (unsigned j=0;j<LIMIT;j++) nodes[j].seen=FALSE;
    SP_DEVINFO_DATA d={.cbSize=sizeof(d)};
    for(DWORD i=0;SetupDiEnumDeviceInfo(set,i,&d);i++) {
        Node fresh={0};
        if (!SetupDiGetDeviceInstanceIdW(set,&d,fresh.id,512,NULL)) continue;
        Node *old=NULL,*empty=NULL;
        for(unsigned j=0;j<LIMIT;j++) {
            if (!nodes[j].id[0]) {if(!empty) empty=&nodes[j];}
            else if (!_wcsicmp(nodes[j].id,fresh.id)) {old=&nodes[j];break;}
        }
        if (!old && !empty) {failed=TRUE;continue;}
        fresh.seen=TRUE;
        fresh.track=old?old->track:(scans || known(fresh.id));
        if (fresh.track) {
            prop(set,&d,SPDRP_SERVICE,fresh.service);
            prop(set,&d,SPDRP_CLASS,fresh.cls);
            fresh.query=CM_Get_DevNode_Status(&fresh.status,&fresh.problem,d.DevInst,0);
            if (kind(fresh.id)==1) disks++;
            if (kind(fresh.id)==2) {controls++; control=fresh;}
            if (!old || old->status!=fresh.status || old->problem!=fresh.problem ||
                old->query!=fresh.query || wcscmp(old->service,fresh.service) || wcscmp(old->cls,fresh.cls))
                line(GetTickCount64()-started,old?"driver":scans?"present":"baseline",fresh.id,&fresh);
        }
        *(old?old:empty)=fresh;
    }
    if(GetLastError()!=ERROR_NO_MORE_ITEMS) failed=TRUE;
    else {
        observe(&history,GetTickCount64()-started,disks,controls,
            control.query==CR_SUCCESS,control.problem,control.service,(control.status & DN_STARTED)!=0,!scans);
        for(unsigned j=0;j<LIMIT;j++) if(nodes[j].id[0] && !nodes[j].seen) {
            if(nodes[j].track) line(GetTickCount64()-started,"absent",nodes[j].id,NULL);
            nodes[j].id[0]=0;
        }
    }
    SetupDiDestroyDeviceInfoList(set);
    scans++;
    if(fflush(timeline)) failed=TRUE;
}
static BOOL beginTrace(void) {
    if(FAILED(StringCchPrintfW(tracePath,MAX_PATH,L"%ls\\USB-timeline.txt",folder))) return FALSE;
    timeline=_wfopen(tracePath,L"wb");
    if(!timeline) return FALSE;
    started=GetTickCount64();
    memset(nodes,0,sizeof(nodes));
    history=(History){0};
    scans=queued=dropped=0;
    failed=FALSE;
    CM_NOTIFY_FILTER filter={.cbSize=sizeof(filter),.Flags=CM_NOTIFY_FILTER_FLAG_ALL_DEVICE_INSTANCES,
        .FilterType=CM_NOTIFY_FILTER_TYPE_DEVICEINSTANCE};
    CONFIGRET rc=CM_Register_Notification(&filter,NULL,notifyUsb,&subscription);
    if(rc!=CR_SUCCESS) subscription=NULL;
    fprintf(timeline,"Windows X4 v4 | USB events (ms since Start) | notification query=%lu\r\n",rc);
    pollUsb();
    return TRUE;
}
static void endTrace(void) {
    if(!timeline) return;
    if(subscription) CM_Unregister_Notification(subscription);
    subscription=NULL;
    pollUsb();
    fprintf(timeline,"End %llu ms | snapshots=%u dropped=%u incomplete=%d\r\n",
            GetTickCount64()-started,scans,dropped,failed);
    if(ferror(timeline)) failed=TRUE;
    if(fclose(timeline)) failed=TRUE;
    timeline=NULL;
}
static BOOL appendTrace(FILE *out) {
    FILE *in=_wfopen(tracePath,L"rb");
    if(!in) return FALSE;
    char buf[4096]; size_t n;
    while((n=fread(buf,1,sizeof(buf),in))>0) if(fwrite(buf,1,n,out)!=n) break;
    BOOL ok=feof(in) && !ferror(in) && !failed;
    fclose(in);
    return ok;
}
