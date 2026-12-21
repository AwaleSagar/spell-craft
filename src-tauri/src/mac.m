#import <ApplicationServices/ApplicationServices.h>
#import <Cocoa/Cocoa.h>
#import <Security/Security.h>
#import <os/log.h>

// All AppKit and AX calls run on the main thread. Keychain reads run on a worker.
static id attr(AXUIElementRef el, NSString *key) {
    if (!el)
        return nil;
    CFTypeRef val = NULL;
    if (AXUIElementCopyAttributeValue(el, (__bridge CFStringRef)key, &val))
        return nil;
    return CFBridgingRelease(val);
}

typedef struct {
    pid_t pid;
    CFRange range;
    CGRect bounds;
} Selection;
static id originalField, originalWindow, hoverField;
static NSString *originalText;
static Selection original, hover;
// YES when nothing was selected and the rewrite covers the whole focused text box.
static BOOL originalWhole;
static NSPanel *badge;
static AXObserverRef observer;
static AXUIElementRef observedApp;
static BOOL observing;
static NSTimer *settle;
static void (*trigger)(void);
static void (*lost)(void);

// YES while Spellcraft itself is the active app (the user is working in one of its windows).
bool sc_active(void) { return NSApp.isActive; }

bool sc_trusted(bool prompt) {
    NSDictionary *options = @{(__bridge NSString *)kAXTrustedCheckOptionPrompt : @(prompt)};
    return AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)options);
}

static NSScreen *screenAt(NSPoint point) {
    for (NSScreen *s in NSScreen.screens)
        if (NSPointInRect(point, s.frame))
            return s;
    return NSScreen.mainScreen;
}

static void position(NSWindow *w, NSPoint point, CGFloat offset) {
    NSRect area = NSInsetRect(screenAt(point).visibleFrame, 9, 9);
    NSSize size = w.frame.size;
    CGFloat y = point.y - size.height - offset;
    if (y < NSMinY(area))
        y = point.y + offset;
    [w setFrameOrigin:NSMakePoint(MAX(NSMinX(area), MIN(point.x, NSMaxX(area) - size.width)),
                                  MAX(NSMinY(area), MIN(y, NSMaxY(area) - size.height)))];
}

void sc_position(void *ptr) {
    NSWindow *w = (__bridge NSWindow *)ptr;
    w.collectionBehavior =
        NSWindowCollectionBehaviorMoveToActiveSpace | NSWindowCollectionBehaviorFullScreenAuxiliary;
    w.level = NSFloatingWindowLevel;
    position(w, NSEvent.mouseLocation, 16);
}

static BOOL equalSelection(Selection a, Selection b) {
    return a.pid == b.pid && a.range.location == b.range.location && a.range.length == b.range.length;
}

static os_log_t logger(void) {
    static os_log_t log;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
      log = os_log_create("com.spellcraft.desktop", "capture");
    });
    return log;
}

static BOOL textRole(NSString *role) {
    return [@[ @"AXTextField", @"AXTextArea", @"AXComboBox" ] containsObject:role];
}

// Chromium and Electron apps (Chrome, VS Code, Cursor, Slack, Claude, Codex) build their
// accessibility tree only after a client asks for it. Returns YES when it was just requested.
static NSMutableSet<NSNumber *> *enabledApps;
static BOOL enableAccessibility(pid_t pid) {
    if (pid <= 0 || pid == getpid() || !AXIsProcessTrusted())
        return NO;
    if (!enabledApps)
        enabledApps = [NSMutableSet new];
    if ([enabledApps containsObject:@(pid)])
        return NO;
    [enabledApps addObject:@(pid)];
    AXUIElementRef app = AXUIElementCreateApplication(pid);
    AXUIElementSetMessagingTimeout(app, 0.25);
    AXError err = AXUIElementSetAttributeValue(app, CFSTR("AXManualAccessibility"), kCFBooleanTrue);
    CFRelease(app);
    return err == kAXErrorSuccess;
}

// Inspect metadata only until a user explicitly requests a rewrite. With allowCaret, a text
// control holding only a caret is returned with range.length == 0.
static id selection(pid_t pid, Selection *out, BOOL bounds, BOOL allowCaret, float timeout,
                    const char **why) {
    *why = "untrusted or own process";
    if (pid <= 0 || pid == getpid() || !AXIsProcessTrusted())
        return nil;
    AXUIElementRef app = AXUIElementCreateApplication(pid);
    AXUIElementSetMessagingTimeout(app, timeout);
    id ref = attr(app, @"AXFocusedUIElement");
    CFRelease(app);
    *why = "no focused element";
    if (!ref)
        return nil;
    AXUIElementRef field = (__bridge AXUIElementRef)ref;
    AXUIElementSetMessagingTimeout(field, timeout);
    NSString *role = attr(field, @"AXRole");
    *why = "secure or unknown field";
    if (!role || [role isEqual:@"AXSecureTextField"] ||
        [attr(field, @"AXSubrole") isEqual:@"AXSecureTextField"] ||
        [attr(field, @"AXProtectedContent") boolValue])
        return nil;
    NSArray *ranges = attr(field, @"AXSelectedTextRanges");
    *why = "multiple selections";
    if (ranges && (![ranges isKindOfClass:NSArray.class] || ranges.count != 1))
        return nil;
    id value = attr(field, @"AXSelectedTextRange");
    *why = "focused element has no text range";
    if (!value || CFGetTypeID((__bridge CFTypeRef)value) != AXValueGetTypeID() ||
        !AXValueGetValue((__bridge AXValueRef)value, kAXValueCFRangeType, &out->range) ||
        out->range.location < 0)
        return nil;
    *why = "empty selection outside a text box";
    if (out->range.length <= 0 && !(allowCaret && textRole(role)))
        return nil;
    out->pid = pid;
    if (bounds) {
        *why = "no selection bounds";
        CFTypeRef box = NULL;
        if (AXUIElementCopyParameterizedAttributeValue(field, kAXBoundsForRangeParameterizedAttribute,
                                                       (__bridge CFTypeRef)value, &box) ||
            !box)
            return nil;
        BOOL ok = CFGetTypeID(box) == AXValueGetTypeID() &&
                  AXValueGetValue((AXValueRef)box, kAXValueCGRectType, &out->bounds);
        CFRelease(box);
        if (!ok || CGRectIsEmpty(out->bounds))
            return nil;
    }
    *why = NULL;
    return ref;
}

static pid_t front(void) { return NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier; }
// macOS prompts (Keychain access for the API key, permission requests) briefly take focus.
// They are not the user switching apps, so they do not invalidate the target.
static BOOL systemPrompt(pid_t pid) {
    NSString *bundle =
        [NSRunningApplication runningApplicationWithProcessIdentifier:pid].bundleIdentifier;
    return bundle && [@[
        @"com.apple.SecurityAgent", @"com.apple.UserNotificationCenter",
        @"com.apple.coreservices.uiagent", @"com.apple.LocalAuthenticationRemoteService"
    ] containsObject:bundle];
}
static void hideBadge(void) {
    [badge orderOut:nil];
    hoverField = nil;
}
void sc_clear(void) {
    originalField = nil;
    originalText = nil;
    originalWindow = nil;
    originalWhole = NO;
    hideBadge();
}

// Terminal scrollback and integrated terminals are never rewritten as a whole or edited.
static BOOL terminalLike(id ref, pid_t pid) {
    NSString *bundle =
        [NSRunningApplication runningApplicationWithProcessIdentifier:pid].bundleIdentifier;
    if (!bundle || [@[
            @"com.apple.Terminal", @"com.googlecode.iterm2", @"com.mitchellh.ghostty",
            @"dev.warp.Warp-Stable"
        ] containsObject:bundle])
        return YES;
    // Integrated terminal emulators often expose an editable helper field.
    // Check control metadata only, never the contents of surrounding elements.
    id node = ref;
    for (int i = 0; node && i < 10; i++) {
        AXUIElementRef el = (__bridge AXUIElementRef)node;
        for (NSString *key in @[ @"AXDOMClassList", @"AXIdentifier", @"AXRoleDescription" ]) {
            NSString *info = [attr(el, key) description].lowercaseString;
            if ([info containsString:@"terminal"] || [info containsString:@"xterm"])
                return YES;
        }
        node = attr(el, @"AXParent");
    }
    return NO;
}

// Only allow edits to explicitly writable text controls. No synthetic keyboard events.
static BOOL writable(id ref, pid_t pid) {
    AXUIElementRef field = (__bridge AXUIElementRef)ref;
    if (terminalLike(ref, pid) || !textRole(attr(field, @"AXRole")))
        return NO;
    Boolean canWrite = false;
    return !AXUIElementIsAttributeSettable(field, kAXSelectedTextAttribute, &canWrite) && canWrite;
}

static const NSUInteger maxWholeField = 20000;

// Captures the selected text, or the whole focused text box when only a caret is in it.
char *sc_capture(bool fromButton) {
    id expected = hoverField;
    sc_clear();
    pid_t pid = front();
    Selection sel = {0};
    const char *why = NULL;
    BOOL fresh = enableAccessibility(pid);
    id ref = selection(pid, &sel, NO, !fromButton, 0.6, &why);
    // A newly requested Chromium tree is built asynchronously.
    for (int i = 0; !ref && fresh && i < 5; i++) {
        usleep(120000);
        ref = selection(pid, &sel, NO, !fromButton, 0.6, &why);
    }
    if (!ref) {
        os_log(logger(), "capture failed: %{public}s", why);
        return NULL;
    }
    if (fromButton && (![ref isEqual:expected] || !equalSelection(sel, hover)))
        return NULL;
    AXUIElementRef field = (__bridge AXUIElementRef)ref;
    BOOL whole = sel.range.length == 0;
    if (whole && terminalLike(ref, pid)) {
        os_log(logger(), "capture failed: caret in terminal");
        return NULL;
    }
    NSString *s = attr(field, whole ? @"AXValue" : @"AXSelectedText");
    if (![s isKindOfClass:NSString.class] || !s.length || !s.UTF8String ||
        (whole && s.length > maxWholeField) ||
        [s lengthOfBytesUsingEncoding:NSUTF8StringEncoding] != strlen(s.UTF8String)) {
        os_log(logger(), "capture failed: unreadable text (whole field: %d)", whole);
        return NULL;
    }
    originalWindow = attr(field, @"AXWindow");
    originalField = ref;
    original = sel;
    originalWhole = whole;
    originalText = [s copy];
    os_log(logger(), "captured %{public}s (%lu UTF-16 units)", whole ? "whole field" : "selection",
           (unsigned long)s.length);
    return strdup(s.UTF8String);
}

static bool invalid(const char *why) {
    os_log(logger(), "target lost: %{public}s", why);
    return false;
}

bool sc_valid(bool editing) {
    if (!originalField)
        return false;
    if (editing && !originalWindow)
        return invalid("no window");
    pid_t active = front();
    if (active != original.pid && active != getpid() && !systemPrompt(active))
        return invalid("another app is active");
    Selection sel = {0};
    const char *why = NULL;
    id ref = selection(original.pid, &sel, NO, originalWhole, 0.4, &why);
    if (!ref)
        return invalid(why);
    if (![ref isEqual:originalField])
        return invalid("focused field changed");
    if (!originalWhole && !equalSelection(original, sel))
        return invalid("selection range changed");
    AXUIElementRef field = (__bridge AXUIElementRef)ref;
    if (originalWindow && ![originalWindow isEqual:attr(field, @"AXWindow")])
        return invalid("window changed");
    if (editing && !writable(ref, sel.pid))
        return invalid("field not writable");
    if (![originalText isEqual:attr(field, originalWhole ? @"AXValue" : @"AXSelectedText")])
        return invalid("text changed");
    return true;
}

bool sc_replace(const char *s) {
    if (!sc_valid(true))
        return false;
    NSString *result = [NSString stringWithUTF8String:s];
    AXUIElementRef field = (__bridge AXUIElementRef)originalField;
    if (!result)
        return false;
    if (originalWhole) {
        // Select the whole text, and write only once the field confirms that selection.
        CFRange all = CFRangeMake(0, (CFIndex)originalText.length);
        AXValueRef range = AXValueCreate(kAXValueCFRangeType, &all);
        AXError err = AXUIElementSetAttributeValue(field, kAXSelectedTextRangeAttribute, range);
        CFRelease(range);
        BOOL selected = NO;
        for (int i = 0; !err && !selected && i < 6; i++) {
            if (i)
                usleep(40000);
            selected = [originalText isEqual:attr(field, @"AXSelectedText")];
        }
        if (!selected)
            return false;
    }
    return AXUIElementSetAttributeValue(field, kAXSelectedTextAttribute, (__bridge CFTypeRef)result) ==
           kAXErrorSuccess;
}

bool sc_copy(const char *s) {
    NSPasteboard *pb = NSPasteboard.generalPasteboard;
    [pb clearContents];
    return [pb setString:[NSString stringWithUTF8String:s] forType:NSPasteboardTypeString];
}

@interface SpellButton : NSButton
@end
@implementation SpellButton
- (void)mouseDown:(NSEvent *)event {
    if (trigger)
        trigger();
}
@end

static void showBadge(void) {
    if (!observing || originalField || !sc_trusted(false))
        return;
    Selection sel = {0};
    const char *why = NULL;
    id field = selection(front(), &sel, YES, NO, 0.18, &why);
    if (!field)
        return;
    if (!badge) {
        badge = [[NSPanel alloc]
            initWithContentRect:NSMakeRect(0, 0, 100, 32)
                      styleMask:NSWindowStyleMaskNonactivatingPanel | NSWindowStyleMaskBorderless
                        backing:NSBackingStoreBuffered
                          defer:NO];
        badge.backgroundColor = NSColor.clearColor;
        badge.opaque = NO;
        badge.level = NSFloatingWindowLevel;
        badge.collectionBehavior =
            NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorFullScreenAuxiliary;
        SpellButton *button = [[SpellButton alloc] initWithFrame:badge.contentView.bounds];
        button.bordered = NO;
        button.wantsLayer = YES;
        button.layer.cornerRadius = 16;
        button.layer.backgroundColor = NSColor.controlAccentColor.CGColor;
        button.attributedTitle = [[NSAttributedString alloc]
            initWithString:@"Enhance"
                attributes:@{
                    NSForegroundColorAttributeName : NSColor.alternateSelectedControlTextColor,
                    NSFontAttributeName : [NSFont systemFontOfSize:13 weight:NSFontWeightMedium]
                }];
        badge.contentView = button;
    }
    hover = sel;
    hoverField = field;
    position(badge,
             NSMakePoint(CGRectGetMaxX(sel.bounds) - 44,
                         NSMaxY(NSScreen.screens.firstObject.frame) - CGRectGetMaxY(sel.bounds)),
             7);
    [badge orderFrontRegardless];
}

static void changed(AXObserverRef __unused obs, AXUIElementRef __unused element,
                    CFStringRef __unused event, void *__unused context) {
    hideBadge();
    [settle invalidate];
    if (observing)
        settle = [NSTimer scheduledTimerWithTimeInterval:.24
                                                 repeats:NO
                                                   block:^(NSTimer *__unused timer) {
                                                     showBadge();
                                                   }];
}

void sc_observe(bool enabled) {
    observing = enabled;
    [settle invalidate];
    hideBadge();
    if (observer) {
        CFRunLoopRemoveSource(CFRunLoopGetMain(), AXObserverGetRunLoopSource(observer),
                              kCFRunLoopCommonModes);
        CFRelease(observer);
        observer = NULL;
    }
    if (observedApp) {
        CFRelease(observedApp);
        observedApp = NULL;
    }
    pid_t pid = front();
    if (!enabled || pid == getpid() || !sc_trusted(false) || AXObserverCreate(pid, changed, &observer))
        return;
    observedApp = AXUIElementCreateApplication(pid);
    AXUIElementSetMessagingTimeout(observedApp, .18);
    for (NSString *name in @[
             @"AXSelectedTextChanged", @"AXFocusedUIElementChanged", @"AXFocusedWindowChanged",
             @"AXWindowMoved", @"AXWindowResized"
         ]) {
        AXObserverAddNotification(observer, observedApp, (__bridge CFStringRef)name, NULL);
    }
    CFRunLoopAddSource(CFRunLoopGetMain(), AXObserverGetRunLoopSource(observer), kCFRunLoopCommonModes);
}

void sc_setup(void (*onClick)(void), void (*onLost)(void)) {
    trigger = onClick;
    lost = onLost;
    [NSWorkspace.sharedWorkspace.notificationCenter
        addObserverForName:NSWorkspaceDidActivateApplicationNotification
                    object:nil
                     queue:NSOperationQueue.mainQueue
                usingBlock:^(NSNotification *__unused note) {
                  if (!systemPrompt(front()))
                      enableAccessibility(front());
                  if (originalField && front() != getpid() && front() != original.pid &&
                      !systemPrompt(front())) {
                      os_log(logger(), "target lost: switched to %{public}@",
                             NSWorkspace.sharedWorkspace.frontmostApplication.bundleIdentifier);
                      sc_clear();
                      lost();
                  }
                  sc_observe(observing);
                }];
    enableAccessibility(front());
}

static NSDictionary *query(void) {
    return @{
        (__bridge id)kSecClass : (__bridge id)kSecClassGenericPassword,
        (__bridge id)kSecAttrService : @"com.spellcraft.desktop.openrouter",
        (__bridge id)kSecAttrAccount : @"openrouter"
    };
}

char *sc_key(void) {
    NSMutableDictionary *q = query().mutableCopy;
    q[(__bridge id)kSecReturnData] = @YES;
    CFTypeRef value = NULL;
    if (SecItemCopyMatching((__bridge CFDictionaryRef)q, &value))
        return NULL;
    NSString *s = [[NSString alloc] initWithData:CFBridgingRelease(value) encoding:NSUTF8StringEncoding];
    return s.length ? strdup(s.UTF8String) : NULL;
}

// 0 = cancelled, 1 = saved, 2 = removed, negative = error
int sc_manage_key(bool remove) {
    NSAlert *alert = [NSAlert new];
    alert.messageText = remove ? @"Remove your API key?" : @"Connect OpenRouter";
    alert.informativeText = remove ? @"Spellcraft will forget the key on this Mac."
                                   : @"Enter your OpenRouter API key. Spellcraft saves it in macOS "
                                     @"Keychain and uses it only for requests to OpenRouter.";
    NSSecureTextField *input = [[NSSecureTextField alloc] initWithFrame:NSMakeRect(0, 0, 320, 28)];
    if (!remove) {
        input.placeholderString = @"sk-or-…";
        alert.accessoryView = input;
        alert.window.initialFirstResponder = input;
    }
    [alert addButtonWithTitle:remove ? @"Remove" : @"Save key"];
    [alert addButtonWithTitle:@"Cancel"];
    if ([alert runModal] != NSAlertFirstButtonReturn)
        return 0;
    NSDictionary *q = query();
    if (remove) {
        OSStatus status = SecItemDelete((__bridge CFDictionaryRef)q);
        return status == errSecSuccess || status == errSecItemNotFound ? 2 : -1;
    }
    NSString *key = [input.stringValue
        stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
    if (![key hasPrefix:@"sk-or-"] || key.length < 15 ||
        [key rangeOfCharacterFromSet:NSCharacterSet.whitespaceAndNewlineCharacterSet].location !=
            NSNotFound)
        return -2;
    NSDictionary *data = @{(__bridge id)kSecValueData : [key dataUsingEncoding:NSUTF8StringEncoding]};
    OSStatus status = SecItemUpdate((__bridge CFDictionaryRef)q, (__bridge CFDictionaryRef)data);
    if (status == errSecItemNotFound) {
        NSMutableDictionary *add = q.mutableCopy;
        [add addEntriesFromDictionary:data];
        status = SecItemAdd((__bridge CFDictionaryRef)add, NULL);
    }
    return status == errSecSuccess ? 1 : -1;
}

void sc_link(bool key) {
    NSString *url =
        key ? @"https://openrouter.ai/settings/keys"
            : @"x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";
    [NSWorkspace.sharedWorkspace openURL:[NSURL URLWithString:url]];
}
