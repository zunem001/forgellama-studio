//go:build windows

package platform

import (
	"runtime"
	"sync"
	"syscall"
	"unsafe"
)

var (
	modUser32               = syscall.NewLazyDLL("user32.dll")
	procRegisterClassExW    = modUser32.NewProc("RegisterClassExW")
	procCreateWindowExW     = modUser32.NewProc("CreateWindowExW")
	procDefWindowProcW      = modUser32.NewProc("DefWindowProcW")
	procGetMessageW         = modUser32.NewProc("GetMessageW")
	procTranslateMessage    = modUser32.NewProc("TranslateMessage")
	procDispatchMessageW    = modUser32.NewProc("DispatchMessageW")
	procPostQuitMessage     = modUser32.NewProc("PostQuitMessage")
	procPostMessageW        = modUser32.NewProc("PostMessageW")
	procDestroyWindow       = modUser32.NewProc("DestroyWindow")
	procLoadImageW          = modUser32.NewProc("LoadImageW")
	procLoadIconW           = modUser32.NewProc("LoadIconW")
	procCreatePopupMenu     = modUser32.NewProc("CreatePopupMenu")
	procAppendMenuW         = modUser32.NewProc("AppendMenuW")
	procDestroyMenu         = modUser32.NewProc("DestroyMenu")
	procGetCursorPos        = modUser32.NewProc("GetCursorPos")
	procSetForegroundWindow = modUser32.NewProc("SetForegroundWindow")
	procTrackPopupMenu      = modUser32.NewProc("TrackPopupMenu")
	procGetModuleHandleW    = modKernel32.NewProc("GetModuleHandleW")
	procShellNotifyIconW    = modShell32.NewProc("Shell_NotifyIconW")
)

const (
	wmDestroy       = 0x0002
	wmCommand       = 0x0111
	wmApp           = 0x8000
	wmTrayIcon      = wmApp + 1
	wmLButtonDblClk = 0x0203
	wmRButtonUp     = 0x0205

	nimAdd    = 0x00000000
	nimModify = 0x00000001
	nimDelete = 0x00000002

	nifMessage = 0x00000001
	nifIcon    = 0x00000002
	nifTip     = 0x00000004

	mfString    = 0x00000000
	mfSeparator = 0x00000800

	tpmRightButton = 0x0002
	tpmBottomAlign = 0x0020

	cmdOpen    = 1001
	cmdChat    = 1002
	cmdStart   = 1003
	cmdRestart = 1004
	cmdStop    = 1005
	cmdExit    = 1006
)

type wndClassExW struct {
	Size       uint32
	Style      uint32
	WndProc    uintptr
	ClsExtra   int32
	WndExtra   int32
	Instance   uintptr
	Icon       uintptr
	Cursor     uintptr
	Background uintptr
	MenuName   *uint16
	ClassName  *uint16
	IconSm     uintptr
}

type point struct {
	X, Y int32
}

type msg struct {
	Hwnd    uintptr
	Message uint32
	WParam  uintptr
	LParam  uintptr
	Time    uint32
	Pt      point
}

type notifyIconDataW struct {
	CbSize           uint32
	Hwnd             uintptr
	UID              uint32
	UFlags           uint32
	UCallbackMessage uint32
	HIcon            uintptr
	SzTip            [128]uint16
	DwState          uint32
	DwStateMask      uint32
	SzInfo           [256]uint16
	UVersion         uint32
	SzInfoTitle      [64]uint16
	DwInfoFlags      uint32
	GuidItem         [16]byte
	HBalloonIcon     uintptr
}

type winTray struct {
	mu      sync.Mutex
	hwnd    uintptr
	hIcon   uintptr
	cb      TrayCallbacks
	stopped bool
	ready   chan struct{}
}

var activeTray *winTray

func StartTray(iconPath string, cb TrayCallbacks) TrayController {
	t := &winTray{
		cb:    cb,
		ready: make(chan struct{}),
	}
	activeTray = t
	go t.run(iconPath)
	<-t.ready
	return t
}

func (t *winTray) run(iconPath string) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()

	hInst, _, _ := procGetModuleHandleW.Call(0)
	clsName, _ := syscall.UTF16PtrFromString("ForgeLlamaStudioTrayClass")

	wndProc := syscall.NewCallback(func(hwnd uintptr, uMsg uint32, wParam, lParam uintptr) uintptr {
		switch uMsg {
		case wmTrayIcon:
			ev := uint32(lParam & 0xFFFF)
			if ev == wmLButtonDblClk {
				if t.cb.OnOpenWindow != nil {
					go t.cb.OnOpenWindow()
				}
				return 0
			}
			if ev == wmRButtonUp {
				t.showMenu(hwnd)
				return 0
			}
		case wmCommand:
			id := int(wParam & 0xFFFF)
			switch id {
			case cmdOpen:
				if t.cb.OnOpenWindow != nil {
					go t.cb.OnOpenWindow()
				}
			case cmdChat:
				if t.cb.OnOpenChat != nil {
					go t.cb.OnOpenChat()
				}
			case cmdStart:
				if t.cb.OnStart != nil {
					go t.cb.OnStart()
				}
			case cmdRestart:
				if t.cb.OnRestart != nil {
					go t.cb.OnRestart()
				}
			case cmdStop:
				if t.cb.OnStop != nil {
					go t.cb.OnStop()
				}
			case cmdExit:
				if t.cb.OnExit != nil {
					go t.cb.OnExit()
				}
			}
			return 0
		case wmDestroy:
			procPostQuitMessage.Call(0)
			return 0
		}
		r, _, _ := procDefWindowProcW.Call(hwnd, uintptr(uMsg), wParam, lParam)
		return r
	})

	wc := wndClassExW{
		Size:      uint32(unsafe.Sizeof(wndClassExW{})),
		WndProc:   wndProc,
		Instance:  hInst,
		ClassName: clsName,
	}
	procRegisterClassExW.Call(uintptr(unsafe.Pointer(&wc)))

	winTitle, _ := syscall.UTF16PtrFromString("ForgeLlama Studio")
	hwnd, _, _ := procCreateWindowExW.Call(
		0,
		uintptr(unsafe.Pointer(clsName)),
		uintptr(unsafe.Pointer(winTitle)),
		0, 0, 0, 0, 0,
		0, 0, hInst, 0,
	)

	// Load embedded PE icon resource ID 1, or .ico file, or default Windows icon
	var hIcon uintptr
	hIcon, _, _ = procLoadImageW.Call(hInst, 1, 1, 32, 32, 0)
	if hIcon == 0 && iconPath != "" {
		if ip, err := syscall.UTF16PtrFromString(iconPath); err == nil {
			hIcon, _, _ = procLoadImageW.Call(0, uintptr(unsafe.Pointer(ip)), 1, 32, 32, 0x0010)
		}
	}
	if hIcon == 0 {
		hIcon, _, _ = procLoadIconW.Call(0, 32512)
	}

	t.mu.Lock()
	t.hwnd = hwnd
	t.hIcon = hIcon
	t.mu.Unlock()

	if hwnd != 0 {
		var nid notifyIconDataW
		nid.CbSize = uint32(unsafe.Sizeof(nid))
		nid.Hwnd = hwnd
		nid.UID = 1
		nid.UFlags = nifMessage | nifIcon | nifTip
		nid.UCallbackMessage = wmTrayIcon
		nid.HIcon = hIcon
		copyUTF16(nid.SzTip[:], "ForgeLlama Studio")
		procShellNotifyIconW.Call(nimAdd, uintptr(unsafe.Pointer(&nid)))
	}

	close(t.ready)

	var m msg
	for {
		ret, _, _ := procGetMessageW.Call(uintptr(unsafe.Pointer(&m)), 0, 0, 0)
		if int32(ret) <= 0 {
			break
		}
		procTranslateMessage.Call(uintptr(unsafe.Pointer(&m)))
		procDispatchMessageW.Call(uintptr(unsafe.Pointer(&m)))
	}

	if hwnd != 0 {
		var nid notifyIconDataW
		nid.CbSize = uint32(unsafe.Sizeof(nid))
		nid.Hwnd = hwnd
		nid.UID = 1
		procShellNotifyIconW.Call(nimDelete, uintptr(unsafe.Pointer(&nid)))
	}
}

func (t *winTray) showMenu(hwnd uintptr) {
	menu, _, _ := procCreatePopupMenu.Call()
	if menu == 0 {
		return
	}
	defer procDestroyMenu.Call(menu)

	addItem := func(id uintptr, label string) {
		p, _ := syscall.UTF16PtrFromString(label)
		procAppendMenuW.Call(menu, mfString, id, uintptr(unsafe.Pointer(p)))
	}
	addSep := func() {
		procAppendMenuW.Call(menu, mfSeparator, 0, 0)
	}

	addItem(cmdOpen, "Open ForgeLlama Studio")
	addItem(cmdChat, "Open Web Chat")
	addSep()
	addItem(cmdStart, "Launch Server")
	addItem(cmdRestart, "Restart Server")
	addItem(cmdStop, "Stop Server")
	addSep()
	addItem(cmdExit, "Exit ForgeLlama Studio")

	var pt point
	procGetCursorPos.Call(uintptr(unsafe.Pointer(&pt)))
	procSetForegroundWindow.Call(hwnd)
	procTrackPopupMenu.Call(menu, tpmRightButton|tpmBottomAlign, uintptr(pt.X), uintptr(pt.Y), 0, hwnd, 0)
	procPostMessageW.Call(hwnd, 0, 0, 0)
}

func (t *winTray) UpdateTooltip(text string) {
	t.mu.Lock()
	hwnd := t.hwnd
	stopped := t.stopped
	t.mu.Unlock()
	if hwnd == 0 || stopped {
		return
	}
	var nid notifyIconDataW
	nid.CbSize = uint32(unsafe.Sizeof(nid))
	nid.Hwnd = hwnd
	nid.UID = 1
	nid.UFlags = nifTip
	copyUTF16(nid.SzTip[:], text)
	procShellNotifyIconW.Call(nimModify, uintptr(unsafe.Pointer(&nid)))
}

func (t *winTray) Stop() {
	t.mu.Lock()
	if t.stopped {
		t.mu.Unlock()
		return
	}
	t.stopped = true
	hwnd := t.hwnd
	t.mu.Unlock()
	if hwnd != 0 {
		procPostMessageW.Call(hwnd, wmDestroy, 0, 0)
	}
}

func copyUTF16(dst []uint16, s string) {
	u, _ := syscall.UTF16FromString(s)
	n := len(u)
	if n > len(dst) {
		n = len(dst)
		u[n-1] = 0
	}
	copy(dst, u[:n])
}
