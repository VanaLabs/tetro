// A non-activating panel keeps the call in front. All AppKit access is on the
// main thread. The recorder supplies state and acknowledges successful marks.
#import <Cocoa/Cocoa.h>
#import <QuartzCore/QuartzCore.h>

static NSString *const TimerKey = @"TetroMenuShowTimer";
static NSString *const CountKey = @"TetroMenuShowCount";
static const CGFloat Width = 196;
static const CGFloat RowHeight = 24;
static BOOL reduceMotion(void) {
    return NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion;
}

// A tiny input history, sampled on the existing icon animation clock.
@interface TetroSignal : NSView
@property(nonatomic) BOOL hot;
- (void)sample:(CGFloat)peak;
@end

@implementation TetroSignal {
    CGFloat levels[4];
}
- (void)sample:(CGFloat)peak {
    memmove(levels,levels+1,3*sizeof(CGFloat));
    levels[3] = MIN(1,MAX(0,peak));
    self.needsDisplay = YES;
}
- (void)drawRect:(NSRect)dirty {
    [(_hot ? NSColor.selectedMenuItemTextColor : NSColor.systemRedColor) setFill];
    for (int i=0;i<4;++i) {
        CGFloat h=2+round(levels[i]*10);
        [[NSBezierPath bezierPathWithRoundedRect:NSMakeRect(i*4,7-h/2,2,h)
            xRadius:1 yRadius:1] fill];
    }
}
@end

@interface TetroRow : NSButton
@property(nonatomic, copy) NSString *command;
@property(nonatomic, strong) NSTextField *caption, *hint;
@property(nonatomic, strong) NSImageView *glyph;
@property(nonatomic, strong) NSColor *accent;
@property(nonatomic, strong) NSTrackingArea *tracking;
@property(nonatomic) BOOL hover;
@property(nonatomic, strong) TetroSignal *signal;
@end

@implementation TetroRow
// Keep the full row clickable, including its text and icon.
- (NSView *)hitTest:(NSPoint)point { return [super hitTest:point] ? self : nil; }
- (BOOL)acceptsFirstMouse:(NSEvent *)event { return YES; }
- (void)updateTrackingAreas {
    [super updateTrackingAreas];
    if (_tracking) [self removeTrackingArea:_tracking];
    _tracking = [[NSTrackingArea alloc] initWithRect:NSZeroRect
        options:NSTrackingMouseEnteredAndExited|NSTrackingActiveAlways|NSTrackingInVisibleRect
        owner:self userInfo:nil];
    [self addTrackingArea:_tracking];
}
- (void)mouseEntered:(NSEvent *)event { self.hover = YES; [self updateColors]; }
- (void)mouseExited:(NSEvent *)event { self.hover = NO; [self updateColors]; }
- (void)updateColors {
    BOOL success = [_command isEqual:@"confirmed"];
    BOOL hot = _hover && self.enabled;
    _signal.hot = hot;
    _signal.needsDisplay = YES;
    NSColor *bg = success ? [NSColor.systemGreenColor colorWithAlphaComponent:.14]
                          : hot ? NSColor.selectedContentBackgroundColor : NSColor.clearColor;
    if (@available(macOS 11.0, *)) {
        [self.effectiveAppearance performAsCurrentDrawingAppearance:^{
            self.layer.backgroundColor = bg.CGColor;
        }];
    } else self.layer.backgroundColor = bg.CGColor;
    NSColor *fg = success ? NSColor.systemGreenColor : hot ? NSColor.selectedMenuItemTextColor :
        self.enabled ? NSColor.labelColor : NSColor.secondaryLabelColor;
    _caption.textColor = fg;
    _hint.textColor = hot || success ? fg : NSColor.secondaryLabelColor;
    _glyph.contentTintColor = hot || success ? fg : _accent ?: NSColor.secondaryLabelColor;
}
- (void)viewDidChangeEffectiveAppearance {
    [super viewDidChangeEffectiveAppearance];
    [self updateColors];
}
@end

@interface TetroPanel : NSPanel <NSWindowDelegate>
@property(nonatomic, strong) NSStatusItem *status;
@property(nonatomic) void (*dispatchAction)(const char *);
@property(nonatomic, strong) NSMutableDictionary *model;
@property(nonatomic, copy) NSString *page;
@property(nonatomic, strong) NSMutableArray<TetroRow *> *rows;
@property(nonatomic) NSInteger selected;
@property(nonatomic) CGFloat y, pulse;
@property(nonatomic) BOOL dark, paused, live;
@property(nonatomic) NSUInteger confirmation;
- (void)render;
- (void)drawStatus;
@end

static TetroPanel *panel;
static BOOL pref(NSString *key) { return [NSUserDefaults.standardUserDefaults boolForKey:key]; }
static NSTextField *label(NSString *text, CGFloat size, BOOL medium) {
    NSTextField *view = [NSTextField labelWithString:text];
    view.font = [NSFont systemFontOfSize:size weight:medium ? NSFontWeightMedium : NSFontWeightRegular];
    view.lineBreakMode = NSLineBreakByTruncatingTail;
    view.usesSingleLineMode = YES;
    [view sizeToFit];
    return view;
}

void tetro_panel_toggle(void);

@implementation TetroPanel
- (void)openFromAccessibility:(id)sender { tetro_panel_toggle(); }
- (BOOL)canBecomeKeyWindow { return YES; }
- (BOOL)canBecomeMainWindow { return NO; }
- (void)windowDidResignKey:(NSNotification *)note { [self orderOut:nil]; }
- (void)cancelOperation:(id)sender { [self orderOut:nil]; }
- (void)keyDown:(NSEvent *)event {
    if (event.keyCode == 53) { [self orderOut:nil]; return; }
    if (event.keyCode == 123 && _page.length) { self.page = @""; [self render]; return; }
    if (event.keyCode == 125 || event.keyCode == 126) {
        if (!_rows.count) return;
        NSInteger n = _rows.count;
        NSInteger delta = event.keyCode == 125 ? 1 : -1;
        if (_selected < 0 && delta < 0) _selected = 0;
        _selected = (_selected + n + delta) % n;
        for (TetroRow *r in _rows) {
            r.hover = r == _rows[_selected];
            [r updateColors];
        }
        return;
    }
    if ((event.keyCode == 36 || event.keyCode == 49 || event.keyCode == 124) &&
        _selected >= 0 && _selected < (NSInteger)_rows.count) {
        TetroRow *r = _rows[_selected];
        if (event.keyCode != 124 || [r.hint.stringValue isEqual:@"›"]) [r performClick:nil];
        return;
    }
    [super keyDown:event];
}
- (void)performRow:(TetroRow *)row {
    NSString *key = row.command;
    if (!key.length) return;
    if ([key isEqual:@"more"] || [key isEqual:@"recent"] || [key isEqual:@"prefs"] || [key isEqual:@"back"]) {
        self.page = [key isEqual:@"back"] ? @"" : key;
        if ([key isEqual:@"recent"]) {
            [_model removeObjectForKey:@"recent"];
            _dispatchAction("recent");
        }
        [self render];
        return;
    }
    if ([key isEqual:TimerKey] || [key isEqual:CountKey]) {
        BOOL value = !pref(key);
        [NSUserDefaults.standardUserDefaults setBool:value forKey:key];
        if ([key isEqual:TimerKey]) _dispatchAction(value ? "timer:on" : "timer:off");
        else if (value) _dispatchAction("count");
        [self render];
        return;
    }
    if (![@[@"highlight",@"pause_recording",@"resume_recording",@"microphone",@"system"] containsObject:key])
        [self orderOut:nil];
    _dispatchAction(key.UTF8String);
}
- (void)add:(NSString *)title key:(NSString *)key icon:(NSString *)symbol hint:(NSString *)hint {
    CGFloat w = Width - 10;
    TetroRow *row = [[TetroRow alloc] initWithFrame:NSMakeRect(5,_y,w,RowHeight)];
    row.command = key;
    row.bordered = NO;
    row.title = @"";
    row.wantsLayer = YES;
    row.layer.cornerRadius = 5;
    row.target = self;
    row.action = @selector(performRow:);
    row.enabled = key.length && ![key isEqual:@"confirmed"];
    row.accessibilityLabel = title;
    row.focusRingType = NSFocusRingTypeNone;
    BOOL mark = [key isEqual:@"highlight"], start = [key isEqual:@"toggle_recording"];
    if ([key isEqual:@"resume_recording"]) row.accent = NSColor.systemOrangeColor;
    if (mark) row.accent = NSColor.systemOrangeColor;
    if (start) row.accent = NSColor.systemRedColor;
    NSImageView *icon = [[NSImageView alloc] initWithFrame:NSMakeRect(7,5,14,14)];
    if (@available(macOS 11.0, *)) {
        icon.image = [NSImage imageWithSystemSymbolName:symbol accessibilityDescription:nil];
    }
    icon.imageScaling = NSImageScaleProportionallyUpOrDown;
    row.glyph = icon;
    [row addSubview:icon];
    NSTextField *right = label(hint ?: @"", [hint isEqual:@"›"] ? 18 : start ? 11 : 12, NO);
    CGFloat rw = MIN(58,ceil(right.frame.size.width));
    right.frame = NSMakeRect(w-rw-8,round((RowHeight-right.frame.size.height)/2),rw,right.frame.size.height);
    row.hint = right;
    [row addSubview:right];
    NSTextField *left = label(title,13,start || mark);
    CGFloat available = w-29-rw-(rw ? 11 : 7);
    if (start && left.frame.size.width > available) {
        left.font = [NSFont systemFontOfSize:12 weight:NSFontWeightMedium];
        [left sizeToFit];
    }
    if (left.frame.size.width > available && rw > 0 && ![hint isEqual:@"›"]) {
        // A custom shortcut can be longer than its default. Preserve the command.
        right.hidden = YES;
        available = w-36;
        row.toolTip = [NSString stringWithFormat:@"%@  %@",title,hint];
    }
    if (left.frame.size.width > available) row.toolTip = title;
    left.frame = NSMakeRect(29,round((RowHeight-left.frame.size.height)/2),available,left.frame.size.height);
    row.caption = left;
    [row addSubview:left];
    if (mark) row.toolTip = @"Highlight the last 30 seconds. Option-click the menu bar icon to do this from your call.";
    if ([key isEqual:@"pause_recording"]) {
        row.signal = [[TetroSignal alloc] initWithFrame:NSMakeRect(w-23,5,14,14)];
        [row addSubview:row.signal];
    }
    [self.contentView addSubview:row];
    [row updateColors];
    if (row.enabled) [_rows addObject:row];
    _y += RowHeight;
}
- (void)separator {
    NSBox *line = [[NSBox alloc] initWithFrame:NSMakeRect(11,_y+4,Width-22,1)];
    line.boxType = NSBoxSeparator;
    [self.contentView addSubview:line];
    _y += 9;
}
- (void)render {
    self.rows = [NSMutableArray array];
    _selected = -1;
    self.contentView.subviews = @[];
    _y = 5;
    BOOL idle = [_model[@"mode"] isEqual:@"idle"];
    BOOL paused = [_model[@"mode"] isEqual:@"paused"];
    BOOL count = pref(CountKey);
    if (_page.length) {
        BOOL prefs = [_page isEqual:@"prefs"];
        [self add:prefs ? @"More" : [_page isEqual:@"recent"] ? @"Recent meetings" : @"Back"
              key:prefs ? @"more" : @"back" icon:@"chevron.left" hint:nil];
        [self separator];
        if (prefs) {
            [self add:@"Show timer" key:TimerKey icon:@"timer" hint:pref(TimerKey) ? @"✓" : nil];
            [self add:@"Show task count" key:CountKey icon:@"checklist" hint:count ? @"✓" : nil];
        } else if ([_page isEqual:@"recent"]) {
            NSArray *meetings = _model[@"recent"];
            if (!meetings.count) [self add:!meetings ? @"Loading…" : [_model[@"unavailable"] boolValue] ?
                @"Meetings unavailable" : @"No meetings yet" key:nil icon:@"clock" hint:nil];
            for (NSArray *m in meetings)
                [self add:m[1] key:[@"meeting:" stringByAppendingString:m[0]] icon:@"doc.text" hint:nil];
        } else {
            if (idle) [self add:@"Import recording…" key:@"import" icon:@"square.and.arrow.down" hint:nil];
            else {
                BOOL mic = [_model[@"mic"] boolValue], sys = [_model[@"system"] boolValue];
                [self add:mic ? @"Unmute microphone" : @"Mute microphone" key:@"microphone"
                    icon:mic ? @"mic.slash" : @"mic" hint:nil];
                [self add:sys ? @"Unmute system audio" : @"Mute system audio" key:@"system"
                    icon:sys ? @"speaker.slash" : @"speaker.wave.2" hint:nil];
            }
            [self add:@"Menu bar settings" key:@"prefs" icon:@"slider.horizontal.3" hint:@"›"];
            [self separator];
            [self add:idle ? @"Quit Tetro" : @"Quit Tetro…" key:@"quit" icon:@"power" hint:nil];
        }
    } else {
        if (_model[@"busy"]) {
            // Keep navigation in place while the recorder changes state.
            [self add:_model[@"busy"] key:nil icon:@"hourglass" hint:nil];
            _y += 2*RowHeight;
        }
        else if (idle) {
            if ([_model[@"ready"] boolValue])
                [self add:[_model[@"call"] boolValue] ? @"Record this call" : @"Start recording"
                    key:@"toggle_recording" icon:@"record.circle" hint:_model[@"startKey"]];
            else [self add:@"Preparing model…" key:nil icon:@"hourglass" hint:nil];
            [self add:@"Recent meetings" key:@"recent" icon:@"clock.arrow.circlepath" hint:@"›"];
            [self add:@"Action items" key:@"action-items" icon:@"checklist" hint:count ? [_model[@"count"] stringValue] : nil];
        } else {
            if (_model[@"marked"]) [self add:@"Highlighted" key:@"confirmed" icon:@"checkmark" hint:_model[@"marked"]];
            else [self add:@"Highlight" key:@"highlight" icon:@"bookmark" hint:_model[@"markKey"]];
            [self add:paused ? @"Resume" : @"Pause" key:paused ? @"resume_recording" : @"pause_recording"
                  icon:paused ? @"play.fill" : @"pause.fill" hint:nil];
            [self add:@"Stop and save" key:@"stop_recording" icon:@"stop.fill" hint:nil];
        }
        [self separator];
        [self add:@"Open Tetro" key:@"open_window" icon:@"macwindow" hint:nil];
        [self add:@"More" key:@"more" icon:@"ellipsis" hint:@"›"];
    }
    CGFloat height = _y+5;
    // Use the status item's actual screen rather than assuming the main display.
    NSWindow *bar = _status.button.window;
    NSRect safe = bar.screen.visibleFrame;
    CGFloat x = MIN(NSMaxX(safe)-Width-4,MAX(NSMinX(safe)+4,NSMaxX(bar.frame)-Width+4));
    CGFloat top = MIN(NSMinY(bar.frame),NSMaxY(safe))-3;
    [self setFrame:NSMakeRect(x,top-height,Width,height) display:YES];
    [self invalidateShadow];
}
- (void)drawStatus {
    if (!_live) return;
    BOOL marked = _model[@"marked"] != nil, paused = _paused;
    NSColor *ink = _dark ? NSColor.whiteColor : NSColor.blackColor;
    CGFloat opacity = _pulse;
    NSImage *art = [NSImage imageWithSize:NSMakeSize(18,18) flipped:YES drawingHandler:^BOOL(NSRect __unused bounds) {
        if (marked) {
            NSBezierPath *tick = [NSBezierPath bezierPath];
            [tick moveToPoint:NSMakePoint(2.7,9.5)];
            [tick lineToPoint:NSMakePoint(7,13.5)];
            [tick lineToPoint:NSMakePoint(15.5,4.5)];
            tick.lineWidth=2.6; tick.lineCapStyle=NSLineCapStyleRound; tick.lineJoinStyle=NSLineJoinStyleRound;
            [NSColor.systemGreenColor setStroke]; [tick stroke];
        } else {
            [ink setFill];
            for (NSValue *v in @[[NSValue valueWithRect:NSMakeRect(1,1,11,6.5)],
                [NSValue valueWithRect:NSMakeRect(6.5,3.8,10.5,5)],
                [NSValue valueWithRect:NSMakeRect(6.5,6,5.5,11)]])
                [[NSBezierPath bezierPathWithRoundedRect:v.rectValue xRadius:.65 yRadius:.65] fill];
            NSRect opening=NSMakeRect(6.5,3,5.5,4.5);
            NSRectFillUsingOperation(opening, NSCompositingOperationClear);
            if (paused) {
                [NSColor.systemOrangeColor setFill];
                NSRectFill(NSMakeRect(7,3.5,1.5,3.5)); NSRectFill(NSMakeRect(10,3.5,1.5,3.5));
            } else {
                [[NSColor.systemRedColor colorWithAlphaComponent:opacity] setFill];
                [[NSBezierPath bezierPathWithOvalInRect:NSMakeRect(7.25,3.25,4,4)] fill];
            }
        }
        return YES;
    }];
    _status.button.image=art;
}
@end

@interface TetroMenuView : NSView
@end
@implementation TetroMenuView
- (void)updateLayer { self.layer.backgroundColor = NSColor.windowBackgroundColor.CGColor; }
- (BOOL)wantsUpdateLayer { return YES; }
- (BOOL)isFlipped { return YES; }
@end

void tetro_panel_install(void *item, void (*callback)(const char *)) {
    panel = [[TetroPanel alloc] initWithContentRect:NSMakeRect(0,0,Width,150)
        styleMask:NSWindowStyleMaskBorderless|NSWindowStyleMaskNonactivatingPanel
        backing:NSBackingStoreBuffered defer:NO];
    panel.status = (__bridge NSStatusItem *)item;
    panel.status.button.accessibilityLabel = NSBundle.mainBundle.infoDictionary[@"CFBundleName"] ?: @"Tetro";
    // VoiceOver invokes the status button directly rather than sending mouse-up.
    panel.status.button.target = panel;
    panel.status.button.action = @selector(openFromAccessibility:);
    panel.dispatchAction = callback;
    panel.model = [@{@"mode":@"idle", @"ready":@NO} mutableCopy];
    panel.delegate = panel;
    panel.level = NSPopUpMenuWindowLevel;
    panel.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces|NSWindowCollectionBehaviorFullScreenAuxiliary;
    panel.releasedWhenClosed = NO;
    panel.hidesOnDeactivate = NO;
    panel.hasShadow = YES;
    panel.opaque = NO;
    panel.backgroundColor = NSColor.clearColor;
    TetroMenuView *view = [[TetroMenuView alloc] initWithFrame:panel.contentView.bounds];
    view.wantsLayer = YES;
    view.layer.cornerRadius = 11;
    view.layer.masksToBounds = YES;
    panel.contentView = view;
    callback(pref(TimerKey) ? "timer:on" : "timer:off");
}

void tetro_panel_toggle(void) {
    if ([NSEvent modifierFlags] & NSEventModifierFlagOption && panel.live && !panel.model[@"busy"]) {
        panel.dispatchAction("highlight");
        return;
    }
    if (panel.visible) { [panel orderOut:nil]; return; }
    panel.page = @"";
    panel.dispatchAction("refresh");
    if (pref(CountKey) && !panel.live) panel.dispatchAction("count");
    [panel render];
    panel.alphaValue = reduceMotion() ? 1 : .4;
    [panel makeKeyAndOrderFront:nil];
    if (!reduceMotion()) [NSAnimationContext runAnimationGroup:^(NSAnimationContext *ctx) {
        ctx.duration=.12; panel.animator.alphaValue=1;
    } completionHandler:nil];
}

void tetro_panel_icon(bool paused, bool dark, double pulse, double level) {
    if (panel.visible && !paused) {
        for (TetroRow *row in panel.rows) [row.signal sample:level];
    }
    panel.live = YES;
    panel.paused = paused;
    panel.dark = dark;
    panel.pulse = pulse;
    [panel drawStatus];
}

void tetro_panel_receive(const char *data) {
    NSDictionary *info = [NSJSONSerialization JSONObjectWithData:
        [[NSString stringWithUTF8String:data] dataUsingEncoding:NSUTF8StringEncoding] options:0 error:nil];
    if (!info) return;
    if (info[@"mode"]) {
        [panel.model removeObjectForKey:@"busy"];
        if ([info[@"mode"] isEqual:@"idle"]) {
            panel.live=NO;
            [panel.model removeObjectForKey:@"marked"];
        }
        if (![info[@"mode"] isEqual:panel.model[@"mode"]]) panel.page=@"";
    }
    if (info[@"marked"] && !panel.live) return;
    if (info[@"recent"]) [panel.model removeObjectForKey:@"unavailable"];
    [panel.model addEntriesFromDictionary:info];
    if (info[@"marked"]) {
        NSUInteger token = ++panel.confirmation;
        [panel drawStatus];
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW,1450*NSEC_PER_MSEC),dispatch_get_main_queue(),^{
            if (panel.confirmation != token) return;
            [panel.model removeObjectForKey:@"marked"];
            [panel drawStatus];
            if (panel.visible) [panel render];
        });
    }
    if (panel.visible) {
        [panel render];
        if (info[@"marked"] && !reduceMotion()) {
            for (TetroRow *row in panel.contentView.subviews) {
                if (![row isKindOfClass:TetroRow.class] || ![row.command isEqual:@"confirmed"]) continue;
                row.glyph.alphaValue = 0;
                [NSAnimationContext runAnimationGroup:^(NSAnimationContext *ctx) {
                    ctx.duration=.16; row.glyph.animator.alphaValue=1;
                } completionHandler:nil];
            }
        }
    }
}
