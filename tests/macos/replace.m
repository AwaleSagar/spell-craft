// Exercise the production capture/replace path with a simulated AX editor.
// The pasteboard is real but private to this test. No permissions or keys needed.
#import <ApplicationServices/ApplicationServices.h>
#import <Cocoa/Cocoa.h>
#import <assert.h>
#import <dlfcn.h>

static NSPasteboard *board;
static NSString *bundle, *value, *selectedText;
static CFRange range;
static NSInteger writes, pastes;
static BOOL acceptSelection, acceptValue, changeSelection, ignorePaste, terminal, enabled;
static NSDictionary *pasteItem;
// A Chromium app refuses AXManualAccessibility and hides its text until AXEnhancedUserInterface.
static BOOL refusesManual, hidden;
static NSInteger enhanced, building;
static NSURL *appURL;

@interface TestApp : NSObject
@end
@implementation TestApp
+ (instancetype)runningApplicationWithProcessIdentifier:(pid_t)pid { return [self new]; }
- (NSString *)bundleIdentifier { return bundle; }
- (NSURL *)bundleURL { return appURL; }
- (NSString *)localizedName { return @"Editor"; }
- (BOOL)isActive { return NO; }
- (NSArray<NSWindow *> *)windows { return @[]; }
- (void)yieldActivationToApplication:(TestApp *)app {}
- (void)activate {}
- (void)activateIgnoringOtherApps:(BOOL)flag {}
- (BOOL)terminated { return NO; }
- (BOOL)activateWithOptions:(NSUInteger)options { return YES; }
- (pid_t)processIdentifier { return 12345; }
@end

@interface TestWorkspace : NSObject
@end
@implementation TestWorkspace
+ (instancetype)sharedWorkspace { return [self new]; }
- (TestApp *)frontmostApplication { return [TestApp new]; }
- (TestApp *)menuBarOwningApplication { return [TestApp new]; }
- (NSNotificationCenter *)notificationCenter { return nil; }
- (BOOL)openURL:(NSURL *)url { abort(); }
@end

@interface NSPasteboard (TestBoard)
@end
@implementation NSPasteboard (TestBoard)
+ (NSPasteboard *)testBoard { return board; }
@end

static id attribute(id element, NSString *key) {
    if ([element isKindOfClass:NSDictionary.class]) return element[key];
    if ([key isEqual:@"AXFocusedUIElement"]) {
        if (building && !--building) hidden = NO;
        return hidden ? nil : @"field";
    }
    if ([key isEqual:@"AXWindow"]) return @"window";
    if ([key isEqual:@"AXFrontmost"]) return @YES;
    if ([key isEqual:@"AXRole"]) return @"AXTextArea";
    if ([key isEqual:@"AXIdentifier"] && terminal) return @"xterm";
    if ([key isEqual:@"AXSelectedTextRange"])
        return CFBridgingRelease(AXValueCreate(kAXValueCFRangeType, &range));
    if ([key isEqual:@"AXSelectedText"]) return selectedText;
    if ([key isEqual:@"AXValue"]) return value;
    if ([key isEqual:@"AXMenuBar"]) {
        pasteItem = @{@"AXMenuItemCmdChar":@"V", @"AXMenuItemCmdModifiers":@0, @"AXEnabled":@(enabled)};
        NSDictionary *other = @{@"AXMenuItemCmdChar":@"V", @"AXMenuItemCmdModifiers":@1, @"AXEnabled":@YES};
        NSDictionary *menu = @{@"AXChildren":@[other, pasteItem]};
        return @{@"AXChildren":@[@{@"AXChildren":@[menu]}]};
    }
    return nil;
}

static AXError readAttribute(AXUIElementRef el, CFStringRef key, CFTypeRef *out) {
    *out = CFBridgingRetain(attribute((__bridge id)el, (__bridge NSString *)key));
    return *out ? kAXErrorSuccess : kAXErrorAttributeUnsupported;
}
static AXError writeAttribute(AXUIElementRef el, CFStringRef key, CFTypeRef data) {
    if (CFEqual(key, CFSTR("AXManualAccessibility")) && refusesManual)
        return kAXErrorAttributeUnsupported;
    if (CFEqual(key, CFSTR("AXEnhancedUserInterface"))) {
        enhanced++;
        building = 6;                  // The tree arrives a few reads later,
        return kAXErrorNotImplemented; // and the request looks refused.
    }
    if (CFEqual(key, kAXSelectedTextAttribute)) {
        writes++;
        if (acceptSelection)
            value = [value stringByReplacingCharactersInRange:NSMakeRange(range.location, range.length)
                                                  withString:(__bridge NSString *)data];
    } else if (CFEqual(key, kAXValueAttribute)) {
        writes++;
        if (acceptValue) value = (__bridge NSString *)data;
        if (changeSelection) range.length = 0;
    }
    return kAXErrorSuccess; // Antigravity reports success even for ignored edits.
}
static AXError perform(AXUIElementRef el, CFStringRef action) {
    assert((__bridge id)el == pasteItem && CFEqual(action, kAXPressAction));
    pastes++;
    if (!ignorePaste)
        value = [value stringByReplacingCharactersInRange:NSMakeRange(range.location, range.length)
                                              withString:[board stringForType:NSPasteboardTypeString]];
    return kAXErrorSuccess;
}

#define NSApp ((TestApp *)nil)
#define NSWorkspace TestWorkspace
#define NSRunningApplication TestApp
#define generalPasteboard testBoard
// Access as macOS 27.3 reports it: to every app, to `allowed` only, or none.
static BOOL everyApp = YES, prompted;
static NSString *allowed;
static CFStringRef targetKey = CFSTR("target"), every = CFSTR("*");
static void *symbol(const char *name) {
    if (!strcmp(name, "kAXTrustedCheckTargetAllApplications")) return &every;
    if (!strcmp(name, "kAXTrustedCheckOptionTargetBundleIdentifier")) return &targetKey;
    return NULL;
}
static Boolean trusted(CFDictionaryRef raw) {
    NSDictionary *options = (__bridge NSDictionary *)raw;
    NSString *target = options[@"target"];
    if ([options[(__bridge NSString *)kAXTrustedCheckOptionPrompt] boolValue]) {
        prompted = YES;
        assert([target isEqual:@"*"]); // Never ask about particular apps.
    }
    return everyApp || (allowed && (!target || [target isEqual:allowed]));
}
#define dlsym(handle, name) symbol(name)
#define AXIsProcessTrusted() (everyApp || allowed)
#define AXIsProcessTrustedWithOptions trusted
#define AXUIElementSetMessagingTimeout(el, timeout) ((void)0)
#define AXUIElementCopyAttributeValue readAttribute
#define AXUIElementSetAttributeValue writeAttribute
#define AXUIElementIsAttributeSettable(el, key, out) (*(out) = true, kAXErrorSuccess)
#define AXUIElementPerformAction perform
#define usleep(duration) ((void)0)
#import "../../src-tauri/src/mac.m"

static void reset(void) {
    writes = pastes = 0;
    bundle = @"com.google.antigravity";
    value = @"LEFT 😀 old RIGHT";
    selectedText = @"old";
    range = CFRangeMake(8, 3);
    acceptSelection = acceptValue = ignorePaste = changeSelection = terminal = NO;
    enabled = YES;
}
static int replace(void) {
    char *captured = sc_capture(false);
    assert(captured && !strcmp(captured, "old"));
    free(captured);
    return sc_replace("new");
}

int main(void) {
    @autoreleasepool {
        board = NSPasteboard.pasteboardWithUniqueName;
        NSPasteboardItem *first = [NSPasteboardItem new];
        [first setString:@"prior" forType:NSPasteboardTypeString];
        [first setString:@"<b>prior</b>" forType:NSPasteboardTypeHTML];
        assert(([board writeObjects:@[first, @"second"]]));
        reset();
        assert(replace() == SC_REPLACED && writes == 2 && pastes == 1);
        assert([value isEqual:@"LEFT 😀 new RIGHT"]);
        assert(board.pasteboardItems.count == 2);
        assert([[board stringForType:NSPasteboardTypeHTML] isEqual:@"<b>prior</b>"]);
        assert([[board.pasteboardItems.lastObject stringForType:NSPasteboardTypeString] isEqual:@"second"]);

        // Chrome and ChatGPT share text only after AXEnhancedUserInterface.
        [enabledApps removeAllObjects];
        reset(); acceptSelection = YES; refusesManual = hidden = YES;
        assert(!sc_capture(false) && enhanced == 0); // Not Chromium: leave the app alone.
        NSString *root = [NSTemporaryDirectory() stringByAppendingPathComponent:NSUUID.UUID.UUIDString];
        NSString *resources = [root stringByAppendingPathComponent:@"Contents/Frameworks/X.framework/Resources"];
        [NSFileManager.defaultManager createDirectoryAtPath:resources withIntermediateDirectories:YES attributes:nil error:nil];
        [NSData.data writeToFile:[resources stringByAppendingPathComponent:@"resources.pak"] atomically:YES];
        appURL = [NSURL fileURLWithPath:root];
        assert(enableAccessibility(12345) > 0 && enhanced == 1); // On switching to the app.
        assert(enableAccessibility(12345) > 0 && enhanced == 1); // Asked once, still building.
        assert(replace() == SC_REPLACED && enhanced == 1);
        [NSFileManager.defaultManager removeItemAtPath:root error:nil];
        appURL = nil; refusesManual = NO;

        // One grant for every app covers apps that were never named.
        for (NSString *app in @[ @"com.apple.TextEdit", @"com.google.Chrome", @"com.example.new" ]) {
            reset(); acceptSelection = YES; bundle = app;
            assert(sc_trusted(false) && !sc_trusted_some() && replace() == SC_REPLACED);
        }
        // Access to chosen apps is not access to every app, and other apps get no request.
        reset(); acceptSelection = YES; everyApp = NO; allowed = bundle;
        assert(!sc_trusted(false) && sc_trusted_some() && replace() == SC_REPLACED);
        bundle = @"com.google.Chrome"; writes = 0;
        assert(!mayControl(12345) && !sc_capture(false) && writes == 0 && !prompted);
        allowed = nil;
        assert(!sc_trusted(false) && !sc_trusted_some() && !sc_capture(false) && !prompted);
        assert(!sc_trusted(true) && prompted);
        everyApp = YES;

        reset(); acceptSelection = YES;
        assert(replace() == SC_REPLACED && writes == 1 && pastes == 0);
        reset(); acceptValue = YES;
        assert(replace() == SC_REPLACED && writes == 2 && pastes == 0);
        // A web editor counts the break between paragraphs differently in its whole text.
        reset(); acceptValue = YES;
        value = @"LEFT a\n\nold two RIGHT"; selectedText = @"old\ntwo"; range = CFRangeMake(6, 7);
        char *shifted = sc_capture(false);
        assert(shifted); free(shifted);
        assert(sc_replace("new") == SC_REPLACED && [value isEqual:@"LEFT a\n\nnew RIGHT"]);
        // Which of two equal texts was selected is unknown: change neither.
        reset(); acceptValue = YES;
        value = @"old two\n\n\nold two"; selectedText = @"old\ntwo"; range = CFRangeMake(6, 7);
        shifted = sc_capture(false);
        assert(shifted); free(shifted);
        assert(sc_replace("new") == SC_NOT_REPLACED && [value isEqual:@"old two\n\n\nold two"]);
        reset(); bundle = @"com.example.other";
        assert(replace() == SC_UNCONFIRMED && pastes == 0);
        reset(); terminal = YES;
        assert(replace() == SC_NOT_REPLACED && writes == 0 && pastes == 0);
        reset(); enabled = NO;
        assert(replace() == SC_UNCONFIRMED && pastes == 0);
        reset(); changeSelection = YES;
        assert(replace() == SC_UNCONFIRMED && pastes == 0);
        reset(); ignorePaste = YES;
        assert(replace() == SC_UNCONFIRMED && pastes == 1);
        assert([[board.pasteboardItems.firstObject stringForType:NSPasteboardTypeString] isEqual:@"prior"]);

        assert(!withPasteText(board, @"temporary", ^BOOL(NSInteger change) {
            [board clearContents];
            [board setString:@"new copy" forType:NSPasteboardTypeString];
            return NO;
        }));
        assert([[board stringForType:NSPasteboardTypeString] isEqual:@"new copy"]);
        [board clearContents];
        [board setData:NSData.data forType:@"org.nspasteboard.ConcealedType"];
        reset();
        assert(replace() == SC_UNCONFIRMED && pastes == 0);
        assert([board.types containsObject:@"org.nspasteboard.ConcealedType"]);
        [board releaseGlobally];
        puts("macOS replacement checks passed");
    }
}
