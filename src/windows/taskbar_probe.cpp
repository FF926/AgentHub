#include <windows.h>
#include <UIAutomation.h>

// Called only on a worker in the MTA. Never run UIA on Explorer's input queue.
template<class T> struct Ref {
    T* ptr = nullptr;
    ~Ref() { if (ptr) ptr->Release(); }
    T* operator->() { return ptr; }
};

extern "C" int agenthub_ranges(HWND bar, RECT* output, int capacity) {
    Ref<IUIAutomation> api;
    Ref<IUIAutomationElement> root;
    Ref<IUIAutomationCondition> all;
    Ref<IUIAutomationElementArray> list;
    if (FAILED(CoCreateInstance(__uuidof(CUIAutomation), nullptr, CLSCTX_INPROC_SERVER,
        IID_PPV_ARGS(&api.ptr))) || FAILED(api->ElementFromHandle(bar, &root.ptr)) ||
        !root.ptr || FAILED(api->CreateTrueCondition(&all.ptr)) ||
        FAILED(root->FindAll(TreeScope_Descendants, all.ptr, &list.ptr)) || !list.ptr) return 0;
    int count = 0, used = 0;
    if (FAILED(list->get_Length(&count)) || count > 2048) return 0;
    bool buttons = false;
    for (int i = 0; i < count; ++i) {
        Ref<IUIAutomationElement> item;
        CONTROLTYPEID type;
        int pid;
        RECT rect;
        if (FAILED(list->GetElement(i,&item.ptr)) || !item.ptr ||
            FAILED(item->get_CurrentControlType(&type)) ||
            FAILED(item->get_CurrentProcessId(&pid)) || pid == (int)GetCurrentProcessId()) continue;
        switch(type) {
        case UIA_ButtonControlTypeId: case UIA_SplitButtonControlTypeId:
        case UIA_ListItemControlTypeId: case UIA_MenuItemControlTypeId:
        case UIA_EditControlTypeId: case UIA_CheckBoxControlTypeId:
        case UIA_TextControlTypeId: case UIA_ImageControlTypeId:
        case UIA_CustomControlTypeId: break;
        default: continue;
        }
        if (FAILED(item->get_CurrentBoundingRectangle(&rect)) || IsRectEmpty(&rect)) continue;
        if (type == UIA_CustomControlTypeId && rect.right - rect.left > 360) continue;
        if (used == capacity) return 0;
        if (type == UIA_ButtonControlTypeId || type == UIA_ListItemControlTypeId) buttons = true;
        output[used++] = rect;
    }
    return buttons ? used : 0;
}
