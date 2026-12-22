#import <ApplicationServices/ApplicationServices.h>
#import <Cocoa/Cocoa.h>
#import <Security/Security.h>
#import <dlfcn.h>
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

// sc_replace results; keep in step with SC_REPLACED/SC_UNCONFIRMED in macos.rs.
enum { SC_NOT_REPLACED = 0, SC_REPLACED = 1, SC_UNCONFIRMED = 2 };

typedef struct {
    pid_t pid;
    CFRange range;
    CGRect bounds;
} Selection;
static id originalField, originalWindow, hoverField;
static NSString *originalText;
// Where the captured text lives: app bundle id, page host (never the full URL), app name.
static NSString *contextBundle, *contextHost, *contextApp;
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
static void (*granted)(void);

// YES while Spellcraft itself is the active app (the user is working in one of its windows).
bool sc_active(void) { return NSApp.isActive; }

// From macOS 27.3 a user can allow Spellcraft to control every app or only chosen ones, and
// AXIsProcessTrusted is true for both. These constants tell them apart. They are looked up by
// name so that Spellcraft also builds with older SDKs and runs on older systems (nil there).
static NSString *constant(const char *name) {
    CFStringRef *value = dlsym(RTLD_DEFAULT, name);
    return value ? (__bridge NSString *)*value : nil;
}
static NSString *targetOption(void) {
    static NSString *option;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
      if (constant("kAXTrustedCheckTargetAllApplications"))
          option = constant("kAXTrustedCheckOptionTargetBundleIdentifier");
    });
    return option;
}
static BOOL trustedFor(NSString *target, BOOL prompt) {
    NSMutableDictionary *options =
        [@{(__bridge NSString *)kAXTrustedCheckOptionPrompt : @(prompt)} mutableCopy];
    if (targetOption() && target)
        options[targetOption()] = target;
    return AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)options);
}

// YES on systems where the user can limit Spellcraft to chosen apps.
bool sc_scoped(void) { return targetOption() != nil; }

// YES when Spellcraft may control every app. Only ever asks for every app, never for a list.
bool sc_trusted(bool prompt) {
    return trustedFor(constant("kAXTrustedCheckTargetAllApplications"), prompt);
}

// YES when Spellcraft may control some apps but not all of them.
bool sc_trusted_some(void) { return sc_scoped() && !sc_trusted(false) && AXIsProcessTrusted(); }

// Check this before sending an app any request: macOS may answer a request to an app that is
// not allowed by asking the user about that one app.
static BOOL mayControl(pid_t pid) {
    if (pid <= 0 || pid == getpid() || !AXIsProcessTrusted())
        return NO;
    if (!sc_scoped() || sc_trusted(false))
        return YES;
    NSString *bundle =
        [NSRunningApplication runningApplicationWithProcessIdentifier:pid].bundleIdentifier;
    return bundle && trustedFor(bundle, NO);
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

void sc_place(void *ptr, double width, double height) {
    NSWindow *w = (__bridge NSWindow *)ptr;
    [w setContentSize:NSMakeSize(width, height)];
    w.collectionBehavior =
        NSWindowCollectionBehaviorMoveToActiveSpace | NSWindowCollectionBehaviorFullScreenAuxiliary;
    w.level = NSFloatingWindowLevel;
    position(w, NSEvent.mouseLocation, 16);
}
// In front of the other apps, without activating Spellcraft: the user's app keeps the keyboard.
void sc_show_unfocused(void *ptr) { [(__bridge NSWindow *)ptr orderFrontRegardless]; }
bool sc_whole(void) { return originalWhole; }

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
// accessibility tree only after a client asks for it.
static BOOL chromium(pid_t pid) {
    NSURL *app = [NSRunningApplication runningApplicationWithProcessIdentifier:pid].bundleURL;
    NSURL *frameworks = [app URLByAppendingPathComponent:@"Contents/Frameworks"];
    NSFileManager *files = NSFileManager.defaultManager;
    for (NSString *name in frameworks ? [files contentsOfDirectoryAtPath:frameworks.path error:nil] : @[])
        if ([name hasSuffix:@".framework"] &&
            [files fileExistsAtPath:[[frameworks.path stringByAppendingPathComponent:name]
                                        stringByAppendingPathComponent:@"Resources/resources.pak"]])
            return YES;
    return NO;
}
// Electron takes AXManualAccessibility. Chrome and ChatGPT refuse it and take only
// AXEnhancedUserInterface, the flag screen readers set. That one can disturb window animations,
// so it is sent only to Chromium apps. They need a few seconds to act on it, so this runs as
// soon as the user switches to an app. Returns how many seconds its tree may still need.
static NSMutableDictionary<NSNumber *, NSDate *> *enabledApps;
static NSTimeInterval enableAccessibility(pid_t pid) {
    const NSTimeInterval build = 4;
    if (!mayControl(pid))
        return 0;
    if (!enabledApps)
        enabledApps = [NSMutableDictionary new];
    NSDate *asked = enabledApps[@(pid)];
    if (asked)
        return MAX(0, build + asked.timeIntervalSinceNow);
    AXUIElementRef app = AXUIElementCreateApplication(pid);
    AXUIElementSetMessagingTimeout(app, 0.25);
    AXError err = AXUIElementSetAttributeValue(app, CFSTR("AXManualAccessibility"), kCFBooleanTrue);
    if (err != kAXErrorSuccess && chromium(pid)) {
        AXError refused = err;
        err = AXUIElementSetAttributeValue(app, CFSTR("AXEnhancedUserInterface"), kCFBooleanTrue);
        os_log(logger(), "asked a Chromium app for its text (AXError %d, then %d)", refused, err);
        // Chromium acts on this flag but still answers "not implemented".
        if (err == kAXErrorNotImplemented)
            err = kAXErrorSuccess;
    }
    CFRelease(app);
    // Permission can be granted while the editor is running. Retry failed requests.
    if (err != kAXErrorSuccess)
        return 0;
    enabledApps[@(pid)] = NSDate.date;
    return build;
}

// Inspect metadata only until a user explicitly requests a rewrite. With allowCaret, a text
// control holding only a caret is returned with range.length == 0.
static id readField(id ref, pid_t pid, Selection *out, BOOL bounds, BOOL allowCaret, float timeout,
                    const char **why);
static id focusedElement(pid_t pid, float timeout) {
    AXUIElementRef app = AXUIElementCreateApplication(pid);
    AXUIElementSetMessagingTimeout(app, timeout);
    id ref = attr(app, @"AXFocusedUIElement");
    CFRelease(app);
    return ref;
}
static id selection(pid_t pid, Selection *out, BOOL bounds, BOOL allowCaret, float timeout,
                    const char **why) {
    *why = "no access to this app, or own process";
    if (!mayControl(pid))
        return nil;
    id ref = focusedElement(pid, timeout);
    *why = "no focused element";
    if (!ref)
        return nil;
    return readField(ref, pid, out, bounds, allowCaret, timeout, why);
}
static BOOL boolAttr(AXUIElementRef el, NSString *name) {
    id val = attr(el, name);
    return [val isKindOfClass:NSNumber.class] && [val boolValue];
}
// The selection of one known text control, read from the control itself. Works while its app
// is in the background, when Chromium and Electron apps report no focused element at all.
static id readField(id ref, pid_t pid, Selection *out, BOOL bounds, BOOL allowCaret, float timeout,
                    const char **why) {
    AXUIElementRef field = (__bridge AXUIElementRef)ref;
    AXUIElementSetMessagingTimeout(field, timeout);
    NSString *role = attr(field, @"AXRole");
    *why = "secure or unknown field";
    if (!role || [role isEqual:@"AXSecureTextField"] ||
        [attr(field, @"AXSubrole") isEqual:@"AXSecureTextField"] ||
        boolAttr(field, @"AXProtectedContent"))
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
    contextBundle = nil;
    contextHost = nil;
    contextApp = nil;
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

// Only the lowercase host of a web URL. Other schemes (file, vscode-file, about) give nil.
static NSString *hostOf(id value) {
    NSURL *url = [value isKindOfClass:NSURL.class]      ? value
                 : [value isKindOfClass:NSString.class] ? [NSURL URLWithString:value]
                                                        : nil;
    NSString *scheme = url.scheme.lowercaseString;
    if (![scheme isEqual:@"http"] && ![scheme isEqual:@"https"])
        return nil;
    NSString *host = url.host.lowercaseString;
    return host.length ? host : nil;
}

// Host of the page that contains the field: the nearest AXWebArea ancestor's AXURL, else the
// window's AXDocument. Reads URL metadata only, within a short time budget, and keeps only the host.
static NSString *pageHost(id ref, id window) {
    CFAbsoluteTime deadline = CFAbsoluteTimeGetCurrent() + 0.3;
    // Start above the field: a text control is never a web area, and the field keeps its own
    // messaging timeout for the later replacement.
    id node = attr((__bridge AXUIElementRef)ref, @"AXParent");
    for (int i = 0; node && i < 60 && CFAbsoluteTimeGetCurrent() < deadline; i++) {
        AXUIElementRef el = (__bridge AXUIElementRef)node;
        AXUIElementSetMessagingTimeout(el, 0.1);
        if ([attr(el, @"AXRole") isEqual:@"AXWebArea"]) {
            NSString *host = hostOf(attr(el, @"AXURL"));
            if (host)
                return host;
            break;
        }
        node = attr(el, @"AXParent");
    }
    if (!window)
        return nil;
    AXUIElementSetMessagingTimeout((__bridge AXUIElementRef)window, 0.1);
    return hostOf(attr((__bridge AXUIElementRef)window, @"AXDocument"));
}

// Captures the selected text, or the whole focused text box when only a caret is in it.
char *sc_capture(bool fromButton) {
    id expected = hoverField;
    sc_clear();
    pid_t pid = front();
    Selection sel = {0};
    const char *why = NULL;
    int tries = enableAccessibility(pid) / .12;
    id ref = selection(pid, &sel, NO, !fromButton, 0.6, &why);
    // A newly requested Chromium tree is built asynchronously.
    for (int i = 0; !ref && i < tries; i++) {
        usleep(120000);
        ref = selection(pid, &sel, NO, !fromButton, 0.6, &why);
    }
    if (!ref) {
        os_log(logger(), "capture failed in %{public}@: %{public}s",
               [NSRunningApplication runningApplicationWithProcessIdentifier:pid].bundleIdentifier, why);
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
    NSRunningApplication *running = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
    contextBundle = running.bundleIdentifier ?: @"";
    contextApp = running.localizedName ?: @"";
    contextHost = pageHost(ref, originalWindow) ?: @"";
    os_log(logger(), "captured %{public}s (%lu UTF-16 units)", whole ? "whole field" : "selection",
           (unsigned long)s.length);
    return strdup(s.UTF8String);
}

// "bundle_id\nhost\napp name" for the current capture, or NULL when nothing is captured.
char *sc_context(void) {
    if (!originalField)
        return NULL;
    NSArray *words = [contextApp ?: @"" componentsSeparatedByCharactersInSet:NSCharacterSet.newlineCharacterSet];
    NSString *s = [NSString stringWithFormat:@"%@\n%@\n%@", contextBundle ?: @"", contextHost ?: @"",
                                             [words componentsJoinedByString:@" "]];
    return s.UTF8String ? strdup(s.UTF8String) : NULL;
}

static bool invalid(const char *why) {
    os_log(logger(), "target lost: %{public}s", why);
    return false;
}

// The text control captured at the start, read again. While the target app is in front, its
// focused element must still be that control. While Spellcraft's popup (or a system prompt) is
// in front, the target app is in the background, and Chromium and Electron apps (Claude, Chrome,
// Slack, VS Code) then report no focused element at all: read the control itself instead.
static id targetSelection(Selection *sel, BOOL targetFront, const char **why) {
    if (targetFront) {
        id ref = selection(original.pid, sel, NO, originalWhole, 0.4, why);
        if (ref && ![ref isEqual:originalField]) {
            *why = "focused field changed";
            return nil;
        }
        return ref;
    }
    // Native apps keep reporting their focused control in the background; it must be ours.
    id focused = focusedElement(original.pid, 0.4);
    if (focused && ![focused isEqual:originalField] &&
        textRole(attr((__bridge AXUIElementRef)focused, @"AXRole"))) {
        *why = "focused field changed";
        return nil;
    }
    return readField(originalField, original.pid, sel, NO, originalWhole, 0.4, why);
}

bool sc_valid(bool editing) {
    if (!originalField)
        return false;
    if (editing && !originalWindow)
        return invalid("no window");
    if (!mayControl(original.pid))
        return invalid("untrusted");
    pid_t active = front();
    BOOL targetFront = active == original.pid;
    if (!targetFront && active != getpid() && !systemPrompt(active))
        return invalid("another app is active");
    Selection sel = {0};
    const char *why = NULL;
    id ref = targetSelection(&sel, targetFront, &why);
    if (!ref)
        return invalid(why);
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

// Asked over Accessibility, so it is current even while the main thread is busy.
static BOOL frontmost(pid_t pid) {
    AXUIElementRef app = AXUIElementCreateApplication(pid);
    AXUIElementSetMessagingTimeout(app, 0.3);
    BOOL yes = boolAttr(app, @"AXFrontmost");
    CFRelease(app);
    return yes;
}
static BOOL focusReturned(pid_t pid, id target, int tries) {
    for (int i = 0; i < tries; i++) {
        if (i)
            usleep(40000);
        if (frontmost(pid) && [focusedElement(pid, 0.3) isEqual:target])
            return YES;
    }
    return NO;
}
// Chromium-based apps apply an edit only to the document that has focus, so the target app
// comes back to the front (as it would after the popup closes) before anything is written.
static BOOL bringForward(pid_t pid, id target) {
    NSRunningApplication *app = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
    if (!app || app.terminated)
        return NO;
    if (@available(macOS 14, *))
        [NSApp yieldActivationToApplication:app];
    [app activateWithOptions:0];
    if (focusReturned(pid, target, 25))
        return YES;
    // In front, but focus did not come back to the control on its own: ask for it once.
    if (!frontmost(pid))
        return NO;
    AXUIElementSetAttributeValue((__bridge AXUIElementRef)target, kAXFocusedAttribute, kCFBooleanTrue);
    return focusReturned(pid, target, 10);
}
static void backToPopup(void) {
    if (@available(macOS 14, *))
        [NSApp activate];
    else
        [NSApp activateIgnoringOtherApps:YES];
}
// After the popup closes, macOS leaves Spellcraft active with no window, so the user's next
// keys go nowhere. Give the keyboard back to the app whose menu bar is showing.
void sc_return_focus(void) {
    if (!NSApp.isActive)
        return;
    for (NSWindow *w in NSApp.windows)
        if (w.visible && w.canBecomeKeyWindow)
            return; // The user still has Settings open.
    NSRunningApplication *app = NSWorkspace.sharedWorkspace.menuBarOwningApplication;
    if (!app || app.processIdentifier == getpid())
        return;
    if (@available(macOS 14, *))
        [NSApp yieldActivationToApplication:app];
    [app activateWithOptions:0];
}
// Whitespace-insensitive form for comparing what an editor reports: rich editors turn spaces
// into no-break spaces, add paragraph breaks and object placeholders.
static NSArray<NSString *> *words(NSString *s) {
    NSMutableCharacterSet *gaps = NSCharacterSet.whitespaceAndNewlineCharacterSet.mutableCopy;
    [gaps addCharactersInString:@"\uFFFC\u200B\u2028\u2029"];
    return [[s componentsSeparatedByCharactersInSet:gaps]
        filteredArrayUsingPredicate:[NSPredicate predicateWithFormat:@"length > 0"]];
}
static NSString *squash(NSString *s) {
    return [s isKindOfClass:NSString.class] ? [words(s) componentsJoinedByString:@" "] : nil;
}
// Where the captured text is in the box's whole text. Web editors can count paragraph breaks
// differently in the two, which shifts the range. Then the captured words must occur exactly
// once, whatever the breaks between them.
static NSRange locate(NSString *raw, NSString *text, NSRange at) {
    if (NSMaxRange(at) <= raw.length && [[raw substringWithRange:at] isEqual:text])
        return at;
    NSMutableArray *parts = [NSMutableArray array];
    for (NSString *word in words(text))
        [parts addObject:[NSRegularExpression escapedPatternForString:word]];
    NSRange none = NSMakeRange(NSNotFound, 0);
    if (!parts.count)
        return none;
    NSString *pattern = [parts componentsJoinedByString:@"[\\s\\u00A0\\uFFFC\\u200B\\u2028\\u2029]+"];
    NSArray *found = [[NSRegularExpression regularExpressionWithPattern:pattern options:0 error:nil]
        matchesInString:raw
                options:0
                  range:NSMakeRange(0, raw.length)];
    return found.count == 1 ? [found[0] range] : none;
}
// Polls the text box until it shows the rewrite. On failure, says what it saw instead; only a
// category, never the text itself.
static BOOL confirmed(AXUIElementRef field, NSString *expected, NSString *rawBefore,
                      BOOL unchangedIsRight, const char **seen, BOOL *alwaysUnchanged) {
    NSString *valueBefore = squash(rawBefore);
    for (int i = 0; i < 15; i++) {
        usleep(40000);
        id raw = attr(field, @"AXValue");
        // Never retry an ambiguous edit, even if the value later reverts.
        if (![rawBefore isEqual:raw])
            *alwaysUnchanged = NO;
        NSString *now = squash(raw);
        if (!now) {
            *seen = "the text became unreadable";
            continue;
        }
        if ((!expected.length || [now containsString:expected]) &&
            (unchangedIsRight || ![now isEqual:valueBefore]))
            return YES;
        *seen = [now isEqual:valueBefore] ? "the text box did not change"
                                          : "the text box changed but does not show the rewrite";
    }
    return NO;
}

// Use Antigravity's own Paste menu item. Never send a global keystroke that
// could land in another app if the user switches focus.
static id pasteCommand(pid_t pid) {
    AXUIElementRef app = AXUIElementCreateApplication(pid);
    AXUIElementSetMessagingTimeout(app, 0.3);
    id bar = attr(app, @"AXMenuBar");
    CFRelease(app);
    for (id heading in attr((__bridge AXUIElementRef)bar, @"AXChildren")) {
        for (id menu in attr((__bridge AXUIElementRef)heading, @"AXChildren")) {
            for (id item in attr((__bridge AXUIElementRef)menu, @"AXChildren")) {
                AXUIElementRef action = (__bridge AXUIElementRef)item;
                // AX represents Command alone as zero additional modifiers.
                if ([[attr(action, @"AXMenuItemCmdChar") lowercaseString] isEqual:@"v"] &&
                    [attr(action, @"AXMenuItemCmdModifiers") isEqual:@0] &&
                    boolAttr(action, @"AXEnabled"))
                    return item;
            }
        }
    }
    return nil;
}

// Pasteboard items are tied to their original owner. Materialize every
// representation before changing ownership or leave the clipboard alone.
static NSArray *snapshot(NSPasteboard *pb) {
    if (@available(macOS 15.4, *)) {
        if (pb.accessBehavior == NSPasteboardAccessBehaviorAlwaysDeny)
            return nil;
    }
    NSArray *items = pb.pasteboardItems;
    if (!items || (!items.count && pb.types.count))
        return nil;
    NSMutableArray *copies = [NSMutableArray array];
    NSUInteger remaining = 16 * 1024 * 1024;
    for (NSPasteboardItem *item in items) {
        if (!item.types.count || [item.types containsObject:@"org.nspasteboard.ConcealedType"] ||
            [item.types containsObject:@"org.nspasteboard.TransientType"])
            return nil;
        NSPasteboardItem *copy = [NSPasteboardItem new];
        for (NSString *type in item.types) {
            NSData *data = [item dataForType:type];
            if (!data || data.length > remaining || ![copy setData:data forType:type])
                return nil;
            remaining -= data.length;
        }
        [copies addObject:copy];
    }
    return copies;
}

static BOOL withPasteText(NSPasteboard *pb, NSString *text, BOOL (^paste)(NSInteger)) {
    NSInteger start = pb.changeCount;
    NSArray *saved = snapshot(pb);
    NSPasteboardItem *temporary = [NSPasteboardItem new];
    if (!saved) {
        os_log(logger(), "paste skipped: cannot safely preserve clipboard");
        return NO;
    }
    if (![temporary setString:text forType:NSPasteboardTypeString] ||
        ![temporary setData:NSData.data forType:@"org.nspasteboard.TransientType"] ||
        pb.changeCount != start)
        return NO;
    NSInteger ours = [pb prepareForNewContentsWithOptions:NSPasteboardContentsCurrentHostOnly];
    @try {
        return [pb writeObjects:@[temporary]] && pb.changeCount == ours && paste(ours);
    } @finally {
        // Do not overwrite a new copy made while the editor processed Paste.
        if (pb.changeCount == ours) {
            [pb prepareForNewContentsWithOptions:NSPasteboardContentsCurrentHostOnly];
            if (saved.count && ![pb writeObjects:saved])
                os_log_error(logger(), "could not restore clipboard after Paste");
        }
    }
}

static BOOL pasteSelection(id target, Selection want, NSString *rawBefore, NSString *result,
                           NSString *full) {
    id command = pasteCommand(want.pid);
    if (!command) {
        os_log(logger(), "paste unavailable: no enabled Paste command");
        return NO;
    }
    AXUIElementRef field = (__bridge AXUIElementRef)target;
    NSPasteboard *pb = NSPasteboard.generalPasteboard;
    return withPasteText(pb, result, ^BOOL(NSInteger change) {
        // Clipboard access can prompt or take time. Recheck the live field,
        // window, range and contents immediately before the only Paste.
        if (![target isEqual:originalField] || !sc_valid(true) ||
            ![rawBefore isEqual:attr(field, @"AXValue")] || !focusReturned(want.pid, target, 1) ||
            pb.changeCount != change) {
            os_log(logger(), "paste skipped: target or clipboard changed");
            return NO;
        }
        if (AXUIElementPerformAction((__bridge AXUIElementRef)command, kAXPressAction)) {
            os_log(logger(), "paste failed: menu action unavailable");
            return NO;
        }
        NSString *expected = squash(full);
        for (int i = 0; i < 15; i++) {
            usleep(40000);
            if ([expected isEqual:squash(attr(field, @"AXValue"))])
                return YES;
        }
        return NO;
    });
}

static int replaceFailed(const char *why) {
    os_log(logger(), "replace failed: %{public}s", why);
    backToPopup();
    return SC_NOT_REPLACED;
}

int sc_replace(const char *s) {
    NSString *result = s ? [NSString stringWithUTF8String:s] : nil;
    if (!result)
        return SC_NOT_REPLACED;
    if (!sc_valid(true))
        return SC_NOT_REPLACED;
    // Keep our own references: nothing below may depend on state that sc_clear() resets.
    id target = originalField;
    NSString *before = [originalText copy];
    BOOL whole = originalWhole;
    Selection want = original;
    AXUIElementRef field = (__bridge AXUIElementRef)target;
    AXUIElementSetMessagingTimeout(field, 0.5);

    if (!bringForward(want.pid, target))
        return replaceFailed("could not return to the text box");
    // Back in the app: the control must still hold the captured selection and text.
    Selection sel = {0};
    const char *why = NULL;
    if (!readField(target, want.pid, &sel, NO, whole, 0.5, &why))
        return replaceFailed(why);
    if (whole || !equalSelection(want, sel)) {
        // Select the captured range (or the whole text), and go on only once the control
        // confirms that exactly the captured text is selected.
        CFRange range = whole ? CFRangeMake(0, (CFIndex)before.length) : want.range;
        AXValueRef box = AXValueCreate(kAXValueCFRangeType, &range);
        AXError err = AXUIElementSetAttributeValue(field, kAXSelectedTextRangeAttribute, box);
        CFRelease(box);
        BOOL selected = NO;
        for (int i = 0; !err && !selected && i < 8; i++) {
            if (i)
                usleep(40000);
            selected = [before isEqual:attr(field, @"AXSelectedText")];
        }
        if (!selected)
            return replaceFailed("could not select the original text again");
    } else if (![before isEqual:attr(field, @"AXSelectedText")]) {
        return replaceFailed("text changed");
    }

    NSString *rawBefore = attr(field, @"AXValue");
    NSString *valueBefore = squash(rawBefore);
    NSString *expected = squash(result);
    BOOL unchangedIsRight = [valueBefore isEqual:expected] || [squash(before) isEqual:expected];

    // First choice: replace only the selected text, so formatting elsewhere and the app's own
    // Undo stay intact. This is what native text views (TextEdit, Notes, Mail) apply.
    AXError err = AXUIElementSetAttributeValue(field, kAXSelectedTextAttribute, (__bridge CFTypeRef)result);
    if (!valueBefore) {
        if (err)
            return replaceFailed("the app refused the edit");
        os_log(logger(), "replaced (unconfirmed: the app does not expose its text)");
        return SC_UNCONFIRMED;
    }
    const char *seen = "the app refused the edit";
    BOOL alwaysUnchanged = YES;
    if (!err && confirmed(field, expected, rawBefore, unchangedIsRight, &seen, &alwaysUnchanged)) {
        os_log(logger(), "replaced and confirmed (%lu UTF-16 units)", (unsigned long)result.length);
        return SC_REPLACED;
    }
    os_log(logger(), "selected-text edit not applied (%{public}s); trying whole-text edit", seen);

    // Rich editors in web views (ChatGPT, Claude) accept that edit but never apply it, while they
    // do apply a write of the box's whole text. Write the same result that way, and only while the
    // box still holds exactly what was captured, at the captured place.
    NSString *raw = attr(field, @"AXValue");
    NSRange at = whole ? NSMakeRange(0, before.length)
                       : NSMakeRange((NSUInteger)want.range.location, (NSUInteger)want.range.length);
    Boolean canSet = false;
    if (!alwaysUnchanged || ![raw isKindOfClass:NSString.class] || ![raw isEqual:rawBefore])
        return replaceFailed("the text box changed during the edit");
    if ((!whole && !sc_valid(true)) || !focusReturned(want.pid, target, 1))
        return replaceFailed("the selection or focus changed during the edit");
    NSRange place = locate(raw, before, at);
    if (place.location == NSNotFound) {
        os_log(logger(), "%lu selected units at %lu+%lu in a text of %lu", (unsigned long)before.length,
               (unsigned long)at.location, (unsigned long)at.length, (unsigned long)raw.length);
        return replaceFailed("the selected text is not in the text box as selected");
    }
    if (!NSEqualRanges(place, at) || ![[raw substringWithRange:place] isEqual:before]) {
        // Found by its words, so without the space around it.
        result = [result stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
        at = place;
    }
    if (AXUIElementIsAttributeSettable(field, kAXValueAttribute, &canSet) || !canSet)
        return replaceFailed("the text box accepts neither kind of edit");
    NSString *full = [raw stringByReplacingCharactersInRange:at withString:result];
    if (AXUIElementSetAttributeValue(field, kAXValueAttribute, (__bridge CFTypeRef)full))
        return replaceFailed("the app refused the whole-text edit");
    if (confirmed(field, expected, rawBefore, unchangedIsRight, &seen, &alwaysUnchanged)) {
        // Leave the caret after the rewrite, as typing it would.
        CFRange caret = CFRangeMake((CFIndex)(at.location + result.length), 0);
        AXValueRef box = AXValueCreate(kAXValueCFRangeType, &caret);
        AXUIElementSetAttributeValue(field, kAXSelectedTextRangeAttribute, box);
        CFRelease(box);
        os_log(logger(), "replaced and confirmed with whole-text edit (%lu UTF-16 units)",
               (unsigned long)result.length);
        return SC_REPLACED;
    }
    if (alwaysUnchanged && !whole && [contextBundle isEqual:@"com.google.antigravity"] &&
        pasteSelection(target, want, rawBefore, result, full)) {
        os_log(logger(), "replaced and confirmed with Antigravity Paste");
        return SC_REPLACED;
    }
    os_log(logger(), "replace not confirmed: %{public}s", seen);
    backToPopup();
    return SC_UNCONFIRMED;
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
// VoiceOver, Voice Control and other assistive tools press buttons this way.
- (BOOL)accessibilityPerformPress {
    if (trigger)
        trigger();
    return YES;
}
@end

static void showBadge(void) {
    if (!observing || originalField || !mayControl(front()))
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
    if (!enabled || !mayControl(pid) || AXObserverCreate(pid, changed, &observer))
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

// Turning Spellcraft on in System Settings sends no public notification, so check for it for a
// few minutes after sending the user there. Then start work at once, without a relaunch.
static NSTimer *trustWatch;
void sc_watch_trust(void) {
    [trustWatch invalidate];
    NSDate *stop = [NSDate dateWithTimeIntervalSinceNow:600];
    trustWatch = [NSTimer scheduledTimerWithTimeInterval:1
                                                 repeats:YES
                                                   block:^(NSTimer *timer) {
                                                     BOOL on = sc_trusted(false);
                                                     if (!on && stop.timeIntervalSinceNow > 0)
                                                         return;
                                                     [timer invalidate];
                                                     if (!on)
                                                         return;
                                                     enableAccessibility(front());
                                                     sc_observe(observing);
                                                     granted();
                                                   }];
    trustWatch.tolerance = .3;
}

void sc_setup(void (*onClick)(void), void (*onLost)(void), void (*onGranted)(void)) {
    trigger = onClick;
    lost = onLost;
    granted = onGranted;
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

// Whether a key is saved, without reading (or decrypting) it.
bool sc_has_key(void) {
    NSMutableDictionary *q = query().mutableCopy;
    q[(__bridge id)kSecReturnAttributes] = @YES;
    CFTypeRef value = NULL;
    OSStatus status = SecItemCopyMatching((__bridge CFDictionaryRef)q, &value);
    if (value)
        CFRelease(value);
    return status == errSecSuccess;
}

// Shows the secure key dialog. Returns the typed text (validated in Rust), or
// NULL when cancelled.
char *sc_ask_key(void) {
    NSAlert *alert = [NSAlert new];
    alert.messageText = @"Connect OpenRouter";
    alert.informativeText = @"Enter your OpenRouter API key. Spellcraft saves it in macOS "
                            @"Keychain and uses it only for requests to OpenRouter.";
    NSSecureTextField *input = [[NSSecureTextField alloc] initWithFrame:NSMakeRect(0, 0, 320, 28)];
    input.placeholderString = @"sk-or-…";
    alert.accessoryView = input;
    alert.window.initialFirstResponder = input;
    [alert addButtonWithTitle:@"Save key"];
    [alert addButtonWithTitle:@"Cancel"];
    if ([alert runModal] != NSAlertFirstButtonReturn)
        return NULL;
    return strdup(input.stringValue.UTF8String ?: "");
}

bool sc_confirm_remove_key(void) {
    NSAlert *alert = [NSAlert new];
    alert.messageText = @"Remove your API key?";
    alert.informativeText = @"Spellcraft will forget the key on this Mac.";
    [alert addButtonWithTitle:@"Remove"];
    [alert addButtonWithTitle:@"Cancel"];
    return [alert runModal] == NSAlertFirstButtonReturn;
}

bool sc_store_key(const char *raw) {
    NSString *key = [NSString stringWithUTF8String:raw];
    if (!key.length)
        return false;
    NSDictionary *q = query();
    NSDictionary *data = @{(__bridge id)kSecValueData : [key dataUsingEncoding:NSUTF8StringEncoding]};
    OSStatus status = SecItemUpdate((__bridge CFDictionaryRef)q, (__bridge CFDictionaryRef)data);
    if (status == errSecItemNotFound) {
        NSMutableDictionary *add = q.mutableCopy;
        [add addEntriesFromDictionary:data];
        status = SecItemAdd((__bridge CFDictionaryRef)add, NULL);
    }
    return status == errSecSuccess;
}

// True when no key remains, including when there was none.
bool sc_delete_key(void) {
    OSStatus status = SecItemDelete((__bridge CFDictionaryRef)query());
    return status == errSecSuccess || status == errSecItemNotFound;
}

void sc_link(bool key) {
    NSString *url =
        key ? @"https://openrouter.ai/settings/keys"
            : @"x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";
    [NSWorkspace.sharedWorkspace openURL:[NSURL URLWithString:url]];
}
