import AVFoundation
import AetherEngine
import MediaAccessibility
import SwiftUI

/// Full-screen playback with an OSD that hides itself while playing.
struct PlayerScreen: View {
    /// The model, made on first use and kept. The page under the player builds a new PlayerScreen on each of its
    /// renders: a model made in `init` was a new AVPlayer and its observers each time (thrown away, but made).
    @State private var made = Made()
    private let make: @MainActor () -> PlayerModel
    private var model: PlayerModel {
        if let model = made.model { return model }
        let model = make()
        made.model = model
        return model
    }
    @Environment(\.dismiss) private var dismiss
    @Environment(Immersion.self) private var immersion
    @Environment(SyncModel.self) private var sync
    @State private var controls = true
    @State private var lastTouch = ContinuousClock.now
    @State private var showNextVersions = false
    /// This title's Versions over the paused player: Choose another version, or the failure card's way on.
    @State private var showVersions = false
    /// Where the card's Settings goes when no version could start: sources or accounts.
    @State private var settingsPlace: SettingsPlace?
    /// When an OSD menu opened; a pick or the next touch clears it.
    @State private var menuOpenedAt: ContinuousClock.Instant?
    /// The controls stay up and Up Next waits while this holds (`PlayerLayout.menuHolds`).
    private var menuOpen: Bool { PlayerLayout.menuHolds(openedAt: menuOpenedAt, now: .now) }
    /// TV: the invisible target that holds focus while the controls are hidden.
    @FocusState private var catcherFocused: Bool
    /// The real window's height, bars included (the player hides them).
    @State private var windowHeight: CGFloat = 0
    @State private var windowWidth: CGFloat = 0
    /// The bottom controls' measured height; a guess until they have shown once.
    @State private var controlsHeight: CGFloat = 200
    /// The safe area's foot (the home indicator), which the drawn subtitles keep clear of.
    @State private var safeBottom: CGFloat = 0
    /// The drawn subtitle's box at full size, for the phone's rule.
    @State private var subtitleBox: CGFloat = 0
    /// Split's second line: the top bar's measured foot, and the line's box (plans/dual-subtitles.md 4 B).
    @State private var topBarFoot: CGFloat = 0
    @State private var secondBox: CGFloat = 0
    /// Skip's and Up Next's measured heights, which the phone's subtitle keeps over.
    @State private var skipHeight: CGFloat = 0
    @State private var upNextHeight: CGFloat = 0
    /// Episodes' way to the title page (section 5, Apple Episodes).
    @Environment(\.openTitle) private var openTitle
    #if os(macOS)
    /// G and H held: the quick shift's hold (D11).
    @State private var shiftKeys: ShiftKeys?
    /// The player holds the keyboard focus itself: pushed over a page whose plain buttons take none (no Full
    /// Keyboard Access), it would inherit none, and its keys and the Playback menu's would reach nothing.
    @FocusState private var keysFocused: Bool
    /// The window's mouse moves, which bring the controls back with the pointer.
    @State private var pointerMoves: Any?
    #endif
    #if os(iOS)
    @State private var pip = PictureInPicture()
    @Environment(FloatingPlayer.self) private var floating
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    /// The level swipes (plans/player-gestures.md): the picture layer's size, the safe area's top, what the
    /// indicator shows, the system volume and brightness they set.
    @State private var swipeArea: CGSize = .zero
    @State private var safeTop: CGFloat = 0
    @State private var levels = SwipeLevel()
    @State private var volume = SystemVolume()
    @State private var keeper = BrightnessKeeper()
    /// VoiceOver or Switch Control, kept from their notifications so the body follows when either starts.
    @State private var assistive = false
    /// The double tap's answer: the side, and a count so a second one restarts it.
    @State private var seekForward: Bool?
    @State private var seekTaps = 0
    /// A hold (plans/hold-to-speed.md): the rate it puts back when the finger lifts, and the one it plays at now.
    @State private var heldRate: Float?
    @State private var holdRate: Float?
    #endif
    /// A zap holds this player (plans/zap.md 2.3): Versions and Episodes leave, and a play that does not start zaps on.
    /// The zap screen's next zap, which takes this player's place; none over a film brought back from Picture in Picture.
    @Environment(\.zapAgain) private var zapAgain
    /// A new zap on the place in front, for a film brought back from Picture in Picture.
    @Environment(\.zap) private var zap
    /// Zap mode is the play's own (its target's `zapAt`), so it outlives the zap screen.
    private var zapping: Bool { model.zap }
    let core: CoreClient

    init(route: PlayRoute, versions: VersionsModel?, core: CoreClient, zap: ZapOrigin? = nil) {
        make = { PlayerModel(route: route, versions: versions, core: core, zap: zap) }
        self.core = core
    }

    #if os(iOS)
    /// The film brought back from Picture in Picture, with its own player and window.
    init(held: FloatingPlayer.Held, core: CoreClient) {
        make = { held.model }
        _pip = State(initialValue: held.pip)
        self.core = core
    }
    #endif

    /// The picture, its overlays and the controls, with their geometry and their changes; `body` adds the places it
    /// leads to and the keys (split in two so the compiler type-checks each in time).
    private var stage: some View {
        ZStack {
            // The player under Versions is inert: nothing in it can be reached, read or pressed.
            ZStack {
                Color.black.ignoresSafeArea()
                Group {
                    // The second engine draws into its own view (plans/apple-second-engine.md 2.4).
                    if model.backend == .aether, let engine = model.aether?.engine {
                        AetherPlayerSurface(engine: engine)
                    } else {
                        VideoSurface(player: model.player, onFirstFrame: model.firstFrame, onLayer: attachLayer)
                    }
                }
                .ignoresSafeArea()
                .accessibilityHidden(true)
                // Taps on the picture toggle the controls. A gesture on the whole
                // screen instead would sit over the menus (Audio, Subtitles, ...)
                // and keep them from opening.
                #if os(tvOS)
                // A remote has no picture to tap: with the controls hidden this
                // invisible target holds focus, and a click or any move brings
                // them back (Play/Pause is on the whole screen, below). Over a start it stays, so Menu cancels and nothing
                // else takes focus by itself, but it brings nothing back: the controls wait for the first frame.
                if !controls, model.playback?.phase != "failed", !model.showEndCard {
                    Button { if !starting { touched(toggle: false) } } label: {
                        Color.clear.frame(maxWidth: .infinity, maxHeight: .infinity).contentShape(Rectangle())
                    }
                    .buttonStyle(BareStyle())
                    .focused($catcherFocused)
                    .onMoveCommand { _ in if !starting { touched(toggle: false) } }
                    .onAppear { if model.segment == nil && !model.showNext { catcherFocused = true } }
                    .ignoresSafeArea()
                    .accessibilityLabel("Show controls")
                }
                #else
                Color.clear
                    .contentShape(Rectangle())
                    .ignoresSafeArea()
                    #if os(macOS)
                    // A double click fills the screen, as in every Mac player.
                    .onTapGesture(count: 2) { NSApp.keyWindow?.toggleFullScreen(nil) }
                    .onTapGesture { touched(toggle: true) }
                    #else
                    // A double tap on either half steps 10 s, as Android does; the single tap waits for it.
                    .onGeometryChange(for: CGSize.self) { $0.size } action: { swipeArea = $0 }
                    .gesture(
                        SpatialTapGesture(count: 2).onEnded { seekTap($0.location) }
                            .exclusively(before: TapGesture().onEnded { touched(toggle: true) })
                    )
                    .gesture(levelSwipe)
                    .gesture(holdGesture)
                    #endif
                    // With the controls hidden, VoiceOver finds one element that brings them back.
                    .accessibilityElement()
                    .accessibilityLabel("Show controls")
                    .accessibilityAddTraits(.isButton)
                    .accessibilityAction { touched(toggle: false) }
                    .accessibilityHidden(controls || starting)
                #endif
                #if os(iOS)
                if levels.shown {
                    LevelIndicator(levels: levels)
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: levels.side == .brightness ? .leading : .trailing)
                        .padding(.horizontal, 40)
                        .transition(.opacity)
                }
                if let holdRate {
                    HoldPill(rate: holdRate)
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
                        .padding(.top, 24)
                        .transition(.opacity)
                }
                if let forward = seekForward {
                    SeekHint(forward: forward)
                        .id(seekTaps)
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: forward ? .trailing : .leading)
                        .padding(.horizontal, 64)
                }
                // In the window for the volume swipe, and so the player answers the buttons; never under VoiceOver or
                // Switch Control, whose viewers keep the system's own volume HUD.
                if !assistive {
                    VolumeControl(volume: volume)
                        .frame(width: 1, height: 1)
                        .allowsHitTesting(false)
                        .accessibilityHidden(true)
                }
                #endif
                StatusOverlay(
                    model: model, back: close, chooseVersion: zapping || model.versions == nil ? nil : { openVersions() },
                settings: { settingsPlace = $0 },
                    overControls: phoneControls
                        ? PlayerLayout.statusOverTransport(windowHeight: windowHeight, safeBottom: safeBottom)
                        : PlayerLayout.statusOverControls(controlsShown: controlsShown, windowHeight: windowHeight, controlsHeight: controlsHeight),
                    spinnerInPlay: phoneControls,
                    zapping: zapping,
                    zapAgain: { zapHost?.again(.press) }
                )
                if controlsShown {
                    PlayerControls(model: model, versions: zapping ? nil : model.versions, back: close, hold: { open in
                        menuOpenedAt = open ? .now : nil
                        lastTouch = .now
                    }, activity: { lastTouch = .now }, pip: pipControl, windowHeight: windowHeight, measured: { controlsHeight = $0 },
                    measuredTop: { topBarFoot = $0 },
                    chooseVersion: zapping || model.versions == nil ? nil : { model.strip = nil; openVersions() },
                    episodes: zapping || model.route.target.season == nil ? nil : { openEpisodes() }, windowWidth: windowWidth, versionsOpen: showVersions)
                        .transition(.opacity)
                }
                // The subtitles, the status line, Skip and Up Next follow the playhead: built in their own view, so a
                // tick re-renders them alone, never the stage (QA R5-23).
                PlayheadView {
                    ZStack { overPicture }
                        .animation(Theme.Motion.panel, value: model.showNext)
                        .animation(Theme.Motion.panel, value: model.segment)
                        // Skip or Up Next appearing closes an open strip (D23).
                        .onChange(of: skipShown || upNextShown, closeStripForPills)
                }
                if model.showEndCard {
                    EndCard(model: model, back: close) { showNextVersions = true }
                        .transition(.opacity)
                }
            }
            .disabled(showVersions)
            .accessibilityHidden(showVersions)
            if showVersions, let versions = model.versions {
                // The versions panel over the player, which waits paused under it (plans/2026-12-18-subtitle-menu-versions-panel.md
                // 2.3): a pick replaces the play, Back returns to it.
                VersionsPanel(model: versions, heading: model.route.target.title, playingKey: model.playback?.key ?? model.route.key,
                              cap: model.hideOverBytes, choose: { key in
                    model.switchVersion(key)
                    closeVersions()
                }, close: { closeVersions() })
                // Modal: VoiceOver, Tab and the TV's focus stay on the page while it covers the player.
                .accessibilityAddTraits(.isModal)
                .transition(.opacity)
            }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.height + $0.safeAreaInsets.top + $0.safeAreaInsets.bottom } action: { windowHeight = $0 }
        // The width inside the safe area, which the bar lays out in.
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { windowWidth = $0 }
        // The viewer's caption settings, read once and again when they change (not on every cue).
        .onReceive(Self.captionChanges) { _ in model.captionInsists = CaptionStyle.systemInsists }
        .onGeometryChange(for: CGFloat.self) { $0.safeAreaInsets.bottom } action: { safeBottom = $0 }
        #if os(iOS)
        .onGeometryChange(for: CGFloat.self) { $0.safeAreaInsets.top } action: { safeTop = $0 }
        .animation(reduceMotion ? nil : .easeOut(duration: levels.shown ? 0.18 : 0.26), value: levels.shown)
        .sensoryFeedback(.impact(weight: .light), trigger: levels.ends)
        // A hold: a firm tap as it begins, a tick at each new speed, nothing as it ends.
        .sensoryFeedback(trigger: holdRate) { old, new in
            guard new != nil else { return nil }
            return old == nil ? .impact(weight: .medium) : .selection
        }
        .task(id: seekTaps) {
            guard seekForward != nil else { return }
            do { try await Task.sleep(for: .milliseconds(700)) } catch { return }
            seekForward = nil
        }
        // The system brightness goes back when the app does, and a return that did not take is tried again when it
        // comes back; Control Center (inactive) changes nothing.
        .onChange(of: scenePhase) { _, phase in
            if phase == .background || (phase == .active && keeper.pending) { keeper.restore() }
        }
        // The second engine's picture goes to Picture in Picture once it shows (plans/iphone-mkv.md).
        // Each engine session's first picture, failovers included; a source that leaves the engine takes its button.
        .onChange(of: model.enginePictures) { attachEngine() }
        .onChange(of: model.backend) { old, _ in if old == .aether { pip.detach(keeping: model.player) } }
        // The volume swipe turned off under the finger: its indicator goes at once.
        .onChange(of: volume.off) { _, off in if off, levels.side == .volume { levels.hideNow() } }
        .onReceive(NotificationCenter.default.publisher(for: UIAccessibility.voiceOverStatusDidChangeNotification)) { _ in
            assistive = assistiveTechRunning
        }
        .onReceive(NotificationCenter.default.publisher(for: UIAccessibility.switchControlStatusDidChangeNotification)) { _ in
            assistive = assistiveTechRunning
        }
        #endif
        // Up Next and Skip animate in `overPicture`, which reads the playhead; the stage never does.
        .animation(Theme.Motion.panel, value: model.showEndCard)
        .animation(Theme.Motion.panel, value: model.statusLine)
        // Said once, as it shows (Trakt's `reconnect` line included, plans/player-bar.md 5.1).
        .onChange(of: model.statusLine) { _, now in if let now { announce(now) } }
    }

    /// What the playhead moves over the picture: the drawn subtitles, the status line, Skip and Up Next, in that order.
    @ViewBuilder private var overPicture: some View {
        // The file's bitmap subtitles (PGS, DVD, DVB) on the second engine, where the disc placed them.
        if model.playback?.phase != "failed" {
            let images = model.subtitleImages
            if !images.isEmpty {
                GeometryReader { geo in
                    ForEach(images.indices, id: \.self) { index in
                        let rect = PlayerLayout.imageCueRect(position: images[index].position, video: model.videoSize, view: geo.size)
                        Image(decorative: images[index].image, scale: 1)
                            .resizable()
                            .frame(width: rect.width, height: rect.height)
                            .position(x: rect.midX, y: rect.midY)
                    }
                }
                .ignoresSafeArea()
                .allowsHitTesting(false)
                .accessibilityHidden(true)
            }
        }
        // Over the controls and their scrim, so a line never reads dimmed with
        // them up (the iPhone walk, round 3); the rules keep it off their buttons.
        // The second subtitle line (plans/dual-subtitles.md 4): Stacked and One box draw it over the first in
        // one block hung from the foot; Split hangs it from the top.
        let first = model.subtitleText
        let second = model.secondText
        let split = model.subtitleLayout == .split
        if first != nil || (second != nil && !split), model.playback?.phase != "failed" {
            GeometryReader { geo in
                let place = subtitlePlace(geo.size)
                let picture = fittedHeight(geo.size)
                // Large: a soft dark floor over the picture's lowest 38% while a line shows (2.1.1).
                if SubtitleLooks.spec(model.subtitleLook).floor, !model.captionInsists {
                    LinearGradient(colors: [.clear, .black.opacity(0.62)], startPoint: .top, endPoint: .bottom)
                        .frame(height: picture * 0.38)
                        .frame(width: geo.size.width, height: (geo.size.height + picture) / 2, alignment: .bottom)
                        .accessibilityHidden(true)
                }
                // Its foot stays put; a larger caption style or a second line grows upward. Scaled as one, so
                // the shrink near the controls takes both lines.
                SubtitleBlock(
                    first: first, second: split ? nil : second, size: model.subtitleSize, look: model.subtitleLook,
                    insists: model.captionInsists, pictureHeight: picture, phone: phoneIdiom,
                    oneBox: model.subtitleLayout == .oneBox, firstHidden: model.subtitle == nil)
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { subtitleBox = $0 }
                    .scaleEffect(place.scale, anchor: .bottom)
                    .frame(width: geo.size.width, height: max(place.foot, 0), alignment: .bottom)
            }
            .ignoresSafeArea()
            .allowsHitTesting(false)
            .animation(Theme.Motion.panel, value: controls)
        }
        if split, let second, model.playback?.phase != "failed" {
            GeometryReader { geo in
                SubtitleBlock(first: nil, second: second, size: model.subtitleSize, look: model.subtitleLook, insists: model.captionInsists,
                              pictureHeight: fittedHeight(geo.size), phone: phoneIdiom, scale: 1)
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { secondBox = $0 }
                    .padding(.top, subtitleTop(geo.size))
                    .frame(width: geo.size.width, height: geo.size.height, alignment: .top)
            }
            .ignoresSafeArea()
            .allowsHitTesting(false)
            .animation(Theme.Motion.panel, value: controls)
        }
        if let status = model.statusLine, model.playback?.phase != "failed" {
            // The status line (a subtitle trouble, a move or pause for heat) for a few seconds, clear of Skip at the other corner.
            Text(status)
                .textFont(Theme.type.callout, relativeTo: .callout)
                .foregroundStyle(.white)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, Theme.Space.s)
                .padding(.vertical, Theme.Space.xs)
                .background(RoundedRectangle(cornerRadius: Theme.Radius.m, style: .continuous).fill(.black.opacity(0.62)))
                .frame(maxWidth: 520, alignment: .leading)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomLeading)
                .padding(.leading, Theme.Space.m)
                .padding(.bottom, PlayerLayout.overlayBottom(controlsShown: controlsShown, controlsHeight: controlsHeight))
                .allowsHitTesting(false)
                .transition(.opacity)
        }
        if skipShown, let segment = model.segment {
            // Netflix places it bottom right on the controls' top line, and it
            // stays there whether or not the controls show.
            SkipButton(segment: segment) { model.skip(segment) }
                .id(segment)
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { skipHeight = $0 }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomTrailing)
                .padding(.trailing, Theme.Space.m)
                .padding(.bottom, PlayerLayout.overlayBottom(controlsShown: controlsShown, controlsHeight: controlsHeight))
                .transition(.opacity)
        }
        if upNextShown {
            // Just over the measured controls while they show; on a short window it waits for them to hide.
            UpNextCard(model: model, short: windowHeight > 0 && windowHeight < PlayerLayout.upNextRoom)
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { upNextHeight = $0 }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomTrailing)
                .padding(.horizontal, Theme.Space.m)
                .padding(.bottom, PlayerLayout.overlayBottom(controlsShown: controlsShown, controlsHeight: controlsHeight))
                .transition(.move(edge: .trailing).combined(with: .opacity))
                .animation(Theme.Motion.panel, value: controls)
        }
    }

    var body: some View {
        stage
        .environment(\.zapHost, zapHost)
        // Back from the card's Settings: the versions are asked again, so a source added there plays.
        .onChange(of: settingsPlace) { old, new in
            if old != nil, new == nil, model.noPick { model.retryPick() }
        }
        .navigationDestination(item: $settingsPlace) { place in
            switch place {
            case .addons: AddonsPage(core: core, sourcesOnly: true)
            }
        }
        .navigationDestination(isPresented: $showNextVersions) {
            if let versions = model.nextVersions, let next = model.next {
                VersionsScreen(model: versions, heading: "S\(next.season):E\(next.episode) \(next.title)", core: core)
            }
        }
        #if os(iOS)
        .onContinuousHover { _ in touched(toggle: false) }
        #endif
        .task(id: model.taskId) { await model.drive() }
        // A zap that did not start counts as one try: the next zap takes this player's place, never a failure card.
        .onChange(of: zapping && model.zapFailed) { _, failed in if failed { zapHost?.again(.auto) } }
        // Back from the background on a new port: the source opens again where it was.
        .onChange(of: core.serverMoves) { model.serverMoved() }
        // The size reaches the file's own tracks as soon as it changes.
        .onChange(of: model.subtitleSize) { model.textSize() }
        .task { await autoHide() }
        // VoiceOver: a two-finger double tap plays or pauses; the scrub gesture leaves.
        #if !os(macOS)
        .accessibilityAction(.magicTap) { model.togglePlay() }
        #endif
        .accessibilityAction(.escape) { escape() }
        .onAppear {
            immersion.enter()
            #if !os(tvOS)
            // No trailer plays under the film: its spare web view and content process go.
            TrailerPlayer.dropSpare()
            #endif
            #if os(iOS)
            #if DEBUG
            if DebugHooks.playUpright, model.lastAcross == nil { model.lastAcross = false }
            #endif
            PlayerOrientation.enter(across: PlayerLayout.opensAcross(lastAcross: model.lastAcross))
            float()
            assistive = assistiveTechRunning
            let levels = levels
            volume.watch { value in
                // The buttons' answer on the right; under VoiceOver the system's HUD answers instead.
                if !(UIAccessibility.isVoiceOverRunning || UIAccessibility.isSwitchControlRunning) { levels.show(.volume, at: Double(value)) }
            }
            #if DEBUG
            WalkLevels.begin(volume)
            #endif
            #endif
            #if os(macOS)
            keysFocused = true
            let model = model
            // The controls stay up while G or H is held, as they do under a held shift button.
            shiftKeys = ShiftKeys(holding: { held in
                menuOpenedAt = held ? .now : nil
                lastTouch = .now
            }) { model.shiftSubtitles(by: $0) }
            // Every move in the window is over the player, which fills it: the controls follow the same moves that
            // bring back the pointer, whatever view lies under it.
            pointerMoves = NSEvent.addLocalMonitorForEvents(matching: .mouseMoved) { event in
                touched(toggle: false)
                return event
            }
            #endif
        }
        .onDisappear {
            immersion.leave()
            #if os(macOS)
            if let pointerMoves { NSEvent.removeMonitor(pointerMoves) }
            pointerMoves = nil
            shiftKeys?.cancel()
            #endif
            #if os(iOS)
            if let across = PlayerOrientation.leave() { model.lastAcross = across }
            keeper.restore()
            #if DEBUG
            // close() put it back while the volume view was in the window; this is the fallback.
            WalkLevels.end(volume)
            #endif
            #endif
            // A film floating in Picture in Picture plays on with its page gone.
            if !model.floating { model.close() }
        }
        .preferredColorScheme(.dark)
        .navigationBarBackButtonHidden()
        #if os(iOS)
        .toolbar(.hidden, for: .navigationBar, .tabBar)
        .statusBarHidden(!controls || starting)
        .persistentSystemOverlays(.hidden)
        // A hardware keyboard on iPad: the Mac's player keys, listed when Command is held.
        .background {
            if !showVersions {
                Group {
                    Button("Play or Pause") { model.togglePlay() }.keyboardShortcut(.space, modifiers: [])
                    Button("Back 10 Seconds") { model.skip(-10) }.keyboardShortcut(.leftArrow, modifiers: [])
                    Button("Forward 10 Seconds") { model.skip(10) }.keyboardShortcut(.rightArrow, modifiers: [])
                    Button("Close Player") { escape() }.keyboardShortcut(.escape, modifiers: [])
                }
                .opacity(0)
                .accessibilityHidden(true)
            }
        }
        #elseif os(macOS)
        .toolbarVisibility(.hidden, for: .windowToolbar)
        .focusable()
        .focusEffectDisabled()
        .focused($keysFocused)
        // The keys come back to the player as a track picker or Versions lets them go; Tab elsewhere keeps its way.
        .onChange(of: model.pickerOpen || showVersions) { _, covered in if !covered { keysFocused = true } }
        // Under Versions the keys are the page's: Escape goes back to the player. With a track picker open the keys
        // are its own: these pass them on.
        .onKeyPress(.space) { playerKey { model.togglePlay() } }
        .onKeyPress(.leftArrow) { playerKey { model.skip(-10) } }
        .onKeyPress(.rightArrow) { playerKey { model.skip(10) } }
        .onKeyPress(.escape) {
            guard !model.pickerOpen else { return .ignored }
            escape()
            return .handled
        }
        // G earlier, H later (D11), held by the shift's own rule (the keyboard's repeats are swallowed); with the
        // controls hidden the press wakes them and shifts at once, so the new value is in sight.
        .onKeyPress(keys: ["g", "h"], phases: [.down, .repeat, .up], action: shiftKey)
        // A release that will never come: the keys went to another window or app, or the subtitle went.
        .onChange(of: keysFocused) { _, focused in if !focused { shiftKeys?.cancel() } }
        .onChange(of: model.timingKey) { shiftKeys?.cancel() }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didResignActiveNotification)) { _ in shiftKeys?.cancel() }
        // A new value as a picker opens or closes, so the menu's bare keys follow it.
        .focusedSceneValue(\.playerKeys, PlayerKeys(model: model, close: close, pickerOpen: model.pickerOpen || showVersions))
        #elseif os(tvOS)
        // Back one step at a time, as Leanback and the Android TV app do: an
        // open menu closes itself first, then the controls hide, then the player leaves.
        .onExitCommand { escape(hidesControls: controlsShown) }
        // The remote's Play/Pause, wherever focus is: it toggles and shows the controls.
        .onPlayPauseCommand {
            model.togglePlay()
            touched(toggle: false)
        }
        #endif
    }

    /// The controls' and end card's ways on in a zap: Zap again in place on the zap screen, else (a film brought back
    /// from Picture in Picture) this player closes and a new zap opens on the place in front. Either way this player
    /// ends first, so a zap past its hold reports and syncs before the next one replaces it.
    private var zapHost: ZapHost? {
        guard let pick = model.zapPick else { return nil }
        let (model, zapAgain, zap, openTitle) = (model, zapAgain, zap, openTitle)
        return ZapHost(pick: pick, again: { ask in
            if let zapAgain {
                end()
                zapAgain(ask)
            } else {
                close()
                zap?(kind: model.zapOrigin?.kind)
            }
        }, fromStart: { model.startOver() }, openTitle: {
            let route = TitleRoute(
                kind: pick.kind, id: pick.itemId, name: pick.name, season: pick.season,
                videoId: pick.season == nil ? nil : pick.videoId)
            // On the zap screen the shell takes the zap off its place and pushes the title in one update (its `push`),
            // so Back and the stack stay right with a title page under the zap; a brought-back film leaves its cover.
            if zapAgain != nil { end() } else { close() }
            openTitle(route)
        })
    }

    /// iOS: Picture in Picture on the video layer; elsewhere nothing.
    private var attachLayer: (@MainActor (AVPlayerLayer) -> Void)? {
        #if os(iOS)
        { [pip] layer in pip.attach(layer) }
        #else
        nil
        #endif
    }

    #if os(iOS)
    /// The picture takes level swipes now (`SwipeRules.active`).
    private var swipesOn: Bool {
        SwipeRules.active(
            phone: UIDevice.current.userInterfaceIdiom == .phone, across: swipeArea.width > swipeArea.height,
            status: overlayStatus, endCard: model.showEndCard, pickerOpen: model.pickerOpen, versions: showVersions,
            floating: model.floating, assistive: assistive)
    }

    /// What the overlay shows over the picture, as `StatusOverlay` decides it.
    private var overlayStatus: PlayerStatus {
        PlayerLayout.status(
            phase: model.playback?.phase, cannotOpen: model.openError != nil,
            firstFrameShown: model.firstFrameMs != nil, waiting: model.waiting, noPick: model.noPick)
    }

    private var levelSwipe: LevelSwipe {
        let (levels, volume, keeper) = (levels, volume, keeper)
        return LevelSwipe(
            enabled: swipesOn, size: swipeArea, bands: SwipeRules.bands(safeTop: safeTop, safeBottom: safeBottom),
            onStart: { side in
                let start: Double? =
                    switch side {
                    case .brightness: keeper.start()
                    case .volume: volume.off ? nil : Double(volume.level)
                    }
                #if DEBUG
                if side == .volume, let start { WalkLevels.found(Float(start)) }
                #endif
                if let start { levels.begin(side, at: start) }
                return start
            },
            onLevel: { side, level in
                switch side {
                case .brightness:
                    keeper.apply(level)
                case .volume:
                    volume.set(Float(level))
                    // A set that did not take turned the swipe off: no level the device does not have.
                    if volume.off {
                        levels.hideNow()
                        return
                    }
                }
                levels.move(to: level)
                lastTouch = .now
            },
            onEnd: {
                levels.end()
                keeper.ended()
                volume.swipeEnded()
            })
    }

    private var holdGesture: HoldSpeed {
        HoldSpeed(
            enabled: swipesOn && model.strip == nil, allowed: model.playingNow, size: swipeArea,
            bands: SwipeRules.bands(safeTop: safeTop, safeBottom: safeBottom),
            onStart: {
                heldRate = model.rate
                holdRate = 2
                model.rate = 2
                withAnimation(Theme.Motion.panel) { controls = false }
            },
            onMove: { dx in
                // ponytail: 2x is the most this player offers: the engine caps video there, AVPlayer's fast forward
                // being unstable above it (AetherEngine#39); 3x and 4x come with an engine that holds them.
                let to = SwipeRules.holdSpeed(dx: dx, step: 48, max: 2)
                guard to != holdRate else { return }
                holdRate = to
                model.rate = to
            },
            onEnd: {
                if let heldRate { model.rate = heldRate }
                heldRate = nil
                holdRate = nil
            })
    }

    /// A double tap steps 10 s back on the left half, forward on the right, while the picture shows.
    private func seekTap(_ at: CGPoint) {
        // With a strip open the first tap only closes it; double tap seeking starts from the next tap (D21).
        if BarRules.pictureTapClosesStrip(model.strip) { return touched(toggle: true) }
        let seeks = SwipeRules.active(
            phone: false, across: true, status: overlayStatus, endCard: model.showEndCard, pickerOpen: model.pickerOpen,
            versions: showVersions, floating: model.floating, assistive: false)
        guard seeks, swipeArea.width > 0 else { return }
        let forward = at.x >= swipeArea.width / 2
        model.skip(forward ? 10 : -10)
        seekForward = forward
        seekTaps += 1
    }

    /// Picture in Picture leaves the page for the places with the film playing
    /// on; bringing it back shows the player again over them; the window's X
    /// ends the film as Back does. A film started here closes a floating one.
    private func float() {
        let (model, pip, floating, sync, dismiss) = (self.model, self.pip, self.floating, self.sync, self.dismiss)
        floating.end(except: model)
        // The window's layer reports first frames while the page is away.
        pip.onFrame = { model.firstFrame() }
        model.windowWatchesFrames = { pip.watchesFrames }
        pip.on(start: {
            model.pictureInPicture(active: true)
            floating.float(.init(model: model, pip: pip))
            dismiss()
        }, restore: floating.restore, stop: {
            model.pictureInPicture(active: false)
            if !floating.stopped(model) {
                model.end()
                sync.playEnded()
            }
        })
    }
    #endif

    #if os(iOS)
    /// The second engine's surface for Picture in Picture, once it shows a picture: the native path's AVPlayerLayer.
    /// AVPlayer's own layer attaches itself from `VideoSurface`.
    // ponytail: the software path's sample buffer window comes back when a platform with Picture in Picture admits
    // software video (`EngineChoice.allowsSoftwareVideo`); the iPhone refuses that path in v1.
    private func attachEngine() {
        guard model.backend == .aether, let layer = model.aether?.engine.nativePlayerLayer else { return }
        pip.attach(layer)
    }
    #endif

    private var pipControl: PipControl? {
        #if os(iOS)
        PipControl(possible: pip.possible, start: pip.start)
        #else
        nil
        #endif
    }

    /// An iPhone: the subtitle looks take their phone share of the picture (2.1.3).
    private var phoneIdiom: Bool {
        #if os(iOS)
        UIDevice.current.userInterfaceIdiom == .phone
        #else
        false
        #endif
    }

    /// The iPhone's controls are up: the waiting spinner turns in their Play circle.
    private var phoneControls: Bool {
        #if os(iOS)
        controlsShown && UIDevice.current.userInterfaceIdiom == .phone
        #else
        false
        #endif
    }

    private var skipShown: Bool {
        PlayerLayout.skipShows(
            segment: model.segment != nil, failed: model.playback?.phase == "failed", endCard: model.showEndCard,
            pickerOpen: model.pickerOpen)
    }

    private var upNextShown: Bool {
        PlayerLayout.showsUpNext(due: model.showNext, controlsShown: controlsShown, menuOpen: menuOpen, windowHeight: windowHeight)
    }

    /// The taller of Skip and Up Next while one shows, both on the foot's right.
    private var pillHeight: CGFloat? {
        [skipShown ? skipHeight : nil, upNextShown ? upNextHeight : nil].compactMap { $0 }.max()
    }

    /// The OSD is on screen: not hidden, and no failure or end card in its place.
    private var controlsShown: Bool {
        controls && model.playback?.phase != "failed" && !model.showEndCard && !starting
    }

    /// A start under way, before its first frame: the loading layer stands alone with its own Back, and the controls
    /// wait for the picture (design/DECISION.md "Loading").
    private var starting: Bool {
        let status = PlayerLayout.status(
            phase: model.playback?.phase, cannotOpen: model.openError != nil,
            firstFrameShown: model.firstFrameMs != nil, waiting: model.waiting, noPick: model.noPick)
        return LoadingRules.starting(status, firstFrame: model.firstFrameMs != nil)
    }

    /// Where the drawn subtitle's box ends and how large it draws: on the
    /// iPhone in the black band under the picture when it holds it, else clear
    /// of the scrubber and the transport (`PhoneFrame.subtitle`); elsewhere at
    /// the picture's foot over the controls.
    private func subtitlePlace(_ size: CGSize) -> (foot: CGFloat, scale: CGFloat) {
        #if os(iOS)
        if UIDevice.current.userInterfaceIdiom == .phone {
            return PhoneFrame.subtitle(
                screenHeight: size.height, pictureHeight: fittedHeight(size), safeBottom: safeBottom,
                controlsShown: controlsShown, scrubberTop: size.height - safeBottom - controlsHeight, boxHeight: subtitleBox,
                pillTop: pillHeight.map { size.height - safeBottom - PlayerLayout.overlayBottom(controlsShown: controlsShown, controlsHeight: controlsHeight) - $0 },
                position: SubtitleLooks.position(model.subtitleLook, model.subtitlePosition),
                stripUnder: controlsShown && model.strip != nil ? topBarFoot : nil)
        }
        #endif
        let look = model.subtitleLook
        // Black band: centred in the film's lower band while it holds the lines and the controls are down.
        if SubtitleLooks.spec(look).band, !controlsShown, !model.captionInsists,
           let foot = SubtitleLooks.bandFoot(screenHeight: size.height, pictureHeight: fittedHeight(size), boxHeight: subtitleBox) {
            return (foot, 1)
        }
        let foot = PlayerLayout.subtitleFoot(
            screenHeight: size.height, pictureHeight: fittedHeight(size), safeBottom: safeBottom,
            controlsShown: controlsShown, controlsHeight: controlsHeight, position: SubtitleLooks.position(look, model.subtitlePosition))
        // Hidden, the foot is the rule's (8% of the picture over its foot); shown, it keeps 10 pt more over the
        // controls, as it had.
        return (controlsShown ? foot - 10 : foot, 1)
    }

    /// Split's second line: its top edge from the screen's top (`PlayerLayout.subtitleTop`), under the top bar while
    /// the controls show.
    private func subtitleTop(_ size: CGSize) -> CGFloat {
        #if os(iOS)
        let top = safeTop
        #else
        let top: CGFloat = 0
        #endif
        return PlayerLayout.subtitleTop(
            screenHeight: size.height, pictureHeight: fittedHeight(size), safeTop: top, controlsShown: controlsShown,
            topBarFoot: topBarFoot, upright: size.height > size.width, boxHeight: secondBox)
    }

    /// Height of the picture fitted into `size`, or the full height before it is known.
    private func fittedHeight(_ size: CGSize) -> CGFloat {
        let video = model.videoSize
        guard video.width > 0, video.height > 0 else { return size.height }
        return min(size.height, size.width * video.height / video.width)
    }

    private func close() {
        end()
        dismiss()
    }

    /// The player's close path without leaving the page: the zap screen or the shell removes it.
    private func end() {
        #if os(iOS) && DEBUG
        // While the volume view is still in the window.
        WalkLevels.end(volume)
        #endif
        model.close()
        sync.playEnded()
    }

    #if os(macOS)
    /// G or H (D11): a press counts while the shift shows; its release always ends its own hold.
    private func shiftKey(_ press: KeyPress) -> KeyPress.Result {
        let down: Bool? = press.phase == .down ? true : press.phase == .up ? false : nil
        let shown = !showVersions && !model.pickerOpen && BarRules.shiftShown(timingKey: model.timingKey)
        let allowed = shown && PlayerLayout.stepperTakes(down: down == true, modifiers: press.modifiers)
        if down == true, allowed { touched(toggle: false) }
        return shiftKeys?.key(press.key == "g" ? -1 : 1, down: down, allowed: allowed) == true ? .handled : .ignored
    }

    /// The player's own keys, not while Versions or a track picker is over it.
    private func playerKey(_ action: () -> Void) -> KeyPress.Result {
        guard !showVersions, !model.pickerOpen else { return .ignored }
        action()
        return .handled
    }
    #endif

    /// Escape or Back: Versions first, then the Style row, then the strip, then (the TV's remote) the controls, then
    /// the player (section 6).
    private func escape(hidesControls: Bool = false) {
        switch BarRules.back(strip: model.strip, style: model.styleOpen, versions: showVersions, hidesControls: hidesControls) {
        case .closeVersions: closeVersions()
        case .closeStyle: withAnimation(Theme.Motion.panel) { model.styleOpen = false }
        case .closeStrip: withAnimation(Theme.Motion.panel) { model.strip = nil }
        case .hideControls: withAnimation(Theme.Motion.panel) { controls = false }
        case .player: close()
        }
    }

    /// Versions over the paused player; the attempt keeps resolving under it.
    private func openVersions() {
        model.cover()
        withAnimation(Theme.Motion.panel) { showVersions = true }
    }

    private func closeVersions() {
        model.uncover()
        withAnimation(Theme.Motion.panel) { showVersions = false }
    }

    private func touched(toggle: Bool) {
        lastTouch = .now
        menuOpenedAt = nil
        // With a strip open, a tap on the picture only closes the strip (D21).
        if toggle, BarRules.pictureTapClosesStrip(model.strip) {
            withAnimation(Theme.Motion.panel) { model.strip = nil }
            return
        }
        withAnimation(Theme.Motion.panel) { controls = toggle ? !controls : true }
    }

    /// The viewer's caption settings changed (System Settings, Captions).
    private static let captionChanges = NotificationCenter.default.publisher(
        for: Notification.Name(kMACaptionAppearanceSettingsChangedNotification as String))

    /// Skip or Up Next appearing closes an open strip (D23).
    private func closeStripForPills(_: Bool, _ now: Bool) {
        if model.strip != nil, BarRules.strip(model.strip, skipOrUpNext: now) == nil { model.strip = nil }
    }

    /// Episodes (section 5, Apple Episodes): the player leaves first, then the title opens on this season and
    /// episode, so the player is never left under it. The title page this player sits on answers for its own title.
    private func openEpisodes() {
        let target = model.route.target
        let route = TitleRoute(kind: target.kind, id: target.itemId, name: target.title, season: target.season, videoId: target.videoId)
        let open = openTitle
        close()
        DispatchQueue.main.async { MainActor.assumeIsolated { open(route) } }
    }

    /// Hides the controls after three quiet seconds of playback, never while
    /// VoiceOver or Switch Control runs: their cursor is no touch, and the
    /// controls would go from under it.
    private func autoHide() async {
        while !Task.isCancelled {
            try? await Task.sleep(for: .milliseconds(500))
            #if DEBUG
            // A walk's picker shot keeps the controls (and the picker in them) up.
            if DebugHooks.openPicker != nil { continue }
            #endif
            if controls, model.playing, !menuOpen, !model.pickerOpen, model.strip == nil, !assistiveTechRunning, ContinuousClock.now - lastTouch > .seconds(3) {
                withAnimation(Theme.Motion.panel) { controls = false }
                #if os(macOS)
                // The pointer goes with the controls and comes back with them on the next move;
                // never while another app is in front.
                if NSApp.isActive { NSCursor.setHiddenUntilMouseMoves(true) }
                #endif
            }
        }
    }

    /// Read live, as either can start while the player is up.
    private var assistiveTechRunning: Bool {
        #if os(macOS)
        NSWorkspace.shared.isVoiceOverEnabled || NSWorkspace.shared.isSwitchControlEnabled
        #else
        UIAccessibility.isVoiceOverRunning || UIAccessibility.isSwitchControlRunning
        #endif
    }
}

/// The one model a player screen keeps across its re-creations.
@MainActor private final class Made {
    var model: PlayerModel?
}

/// "Skip intro" and the like: it says only what it skips, never where its times came from. It takes focus when
/// it appears, so a remote can press it without opening the controls.
private struct SkipButton: View {
    let segment: Segment
    let skip: () -> Void
    @FocusState private var focused: Bool

    var body: some View {
        // A white pill: the ring shows only with focus, as on every pill.
        Button(action: skip) { Label(segment.label, glyph: "skip-forward") }
            .buttonStyle(PillButtonStyle(prominent: true))
            .focused($focused)
            .onAppear { focused = true }
    }
}

#if os(tvOS)
/// The label alone: no focus mark, for the invisible target behind hidden controls.
private struct BareStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View { configuration.label }
}
#endif

/// The drawn subtitle lines: the first, and the second over it at 85% (plans/dual-subtitles.md 4), 0.25 em apart,
/// each in its own box, or both in one (One box). VoiceOver reads only the first: two languages read in a row are
/// noise. `scale` is the second line's size (Split draws it at full size, alone). They draw in the profile's look
/// (plans/2026-12-18-subtitle-menu-versions-panel.md 2.1), or in the viewer's caption style for Classic and while
/// that style insists on its own background.
struct SubtitleBlock: View {
    let first: String?
    let second: String?
    let size: SubtitleSize
    let look: SubtitleLook
    /// The viewer's caption settings decide the background (`PlayerModel.captionInsists`).
    let insists: Bool
    /// The picture's own height: the look's size is a share of it (2.1.3).
    let pictureHeight: CGFloat
    /// An iPhone: the look's phone share.
    let phone: Bool
    var oneBox = false
    /// The player's own file subtitles were never spoken line by line, so the file's are not; an addon track's
    /// lines stay readable, as they were.
    var firstHidden = false
    var scale = PlayerLayout.secondScale
    /// Settings' previews: their own size (the tile's), and a narrow side margin.
    var fixedPoints: CGFloat?
    var side = Theme.Space.l
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        let style = CaptionStyle.current
        let drawn = SubtitleLooks.drawn(look, systemInsists: insists)
        let points = fixedPoints ?? SubtitleLooks.dynamicType(
            SubtitleLooks.points(look, pictureHeight: pictureHeight, phone: phone, size: size, captionScale: style.scale), size: typeSize)
        VStack(spacing: points * 0.25) {
            if let second {
                line(second, style: style, points: points * scale, drawn: drawn)
                    .accessibilityHidden(true)
            }
            if let first {
                line(first, style: style, points: points, drawn: drawn)
                    .accessibilityHidden(firstHidden)
            }
        }
        // One box: one box behind both lines and the gap between them.
        .modifier(CaptionBox(on: oneBox && !drawn, style: style, fill: style.oneBoxFill))
        .modifier(LookOneBox(on: oneBox && drawn, look: look, points: points))
        .padding(.horizontal, side)
    }

    @ViewBuilder private func line(_ text: String, style: CaptionStyle, points: CGFloat, drawn: Bool) -> some View {
        if drawn {
            LookLines(text: text, look: look, points: points, face: style.face, unboxed: oneBox)
        } else {
            SubtitleLine(text: CueWrap.wrap(text, limit: SubtitleLooks.spec(look).limit), style: style, points: points, boxed: !oneBox)
        }
    }
}

/// Subtitle text in the viewer's caption style (Classic, and any look while the style insists): by default white on
/// a dark box so it reads on any picture.
private struct SubtitleLine: View {
    let text: String
    let style: CaptionStyle
    /// After the look's share, the Size step, the caption scale and Dynamic Type.
    let points: CGFloat
    /// Its own caption box and the style's colour behind its glyphs; in One box the block's one box stands in for
    /// both, so nothing draws twice.
    var boxed = true

    var body: some View {
        Text(text)
            .font(style.face.map { .custom($0, fixedSize: points) } ?? .system(size: points, weight: .semibold))
            .foregroundStyle(style.text)
            .modifier(CaptionEdge(edge: style.edge))
            .background(boxed ? style.highlight : .clear)
            .multilineTextAlignment(.center)
            .modifier(CaptionBox(on: boxed, style: style, fill: style.window))
    }
}

/// The caption box: the style's padding, corner radius and fill around a line, or around both in One box.
private struct CaptionBox: ViewModifier {
    let on: Bool
    let style: CaptionStyle
    let fill: Color

    func body(content: Content) -> some View {
        if on {
            content
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                .background(RoundedRectangle(cornerRadius: style.radius).fill(fill))
        } else {
            content
        }
    }
}

/// Where the card's Settings goes.
private enum SettingsPlace: Hashable { case addons }

/// Starting, buffering, a failed source and a failed playback, in words.
private struct StatusOverlay: View {
    let model: PlayerModel
    let back: () -> Void
    /// Opens this title's Versions over the player: failover only tries the
    /// same release from other sources, so another version is the way on.
    let chooseVersion: (() -> Void)?
    /// Settings, Addons or Accounts: the shared table's Settings when no version could start.
    let settings: (SettingsPlace) -> Void
    /// Set when the shown controls reach the middle: the waiting status sits
    /// this far up, just over them (PlayerLayout.statusOverControls).
    var overControls: CGFloat?
    /// The iPhone's controls are up: their Play circle shows the spinner, so only the words show here.
    var spinnerInPlay = false
    /// A zap plays: a failure before the first frame shows no card, the next zap takes the player's place.
    var zapping = false
    /// A zap's card after its first frame: Zap again first.
    var zapAgain: () -> Void = {}
    /// The way on takes focus when the failure shows, so a remote is on it;
    /// after a Try again, Try again keeps it.
    @FocusState private var focus: FailureAction?
    @Environment(ProfileSession.self) private var profiles: ProfileSession?

    /// The card's actions, the first the way on with focus. A view that could
    /// not open has no offer, and its Try again opens it again.
    @ViewBuilder private func actions(_ order: [FailureAction], cannotOpen: Bool) -> some View {
        ForEach(order, id: \.self) { action in
            button(action, cannotOpen: cannotOpen)
                .buttonStyle(PillButtonStyle(prominent: action == order.first))
                .fixedSize()
                .focused($focus, equals: action)
        }
    }

    private func button(_ action: FailureAction, cannotOpen: Bool) -> Button<Text> {
        let label = PlayerLayout.failureLabel(action, offer: model.playback?.offer?.label)
        return switch action {
        case .offer: Button(label) { if let key = model.playback?.offer?.key { model.switchVersion(key) } }
        case .playFromDevice: Button(label) { if let key = kept { model.switchVersion(key) } }
        case .retry: Button(label) { if cannotOpen { model.reopen() } else if model.noPick { model.retryPick() } else { model.retry() } }
        case .choose, .versions: Button(label) { chooseVersion?() }
        case .settingsAddons: Button(label) { settings(.addons) }
        case .back: Button(label, action: back)
        case .zapAgain: Button(label, action: zapAgain)
        }
    }

    /// The source kept on this device, which plays with no source in reach.
    private var kept: String? { PlayerLayout.kept(model.versions?.snapshot) }

    /// A headline, one line per reason, and the actions.
    private func card(_ headline: String, lines: [String], order: [FailureAction], cannotOpen: Bool = false) -> some View {
        // A zap offers no other version or offer: release names carry the title.
        let order = zapping ? ZapRules.failureActions : order
        return VStack(alignment: .leading, spacing: Theme.Space.s) {
            Text(headline)
                .display(Theme.type.title1)
            // A Try again that failed again at once: the card stays and says it tried.
            if let note = PlayerLayout.failureNote(tryingAgain: model.tryingAgain) {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small).tint(Theme.Palette.text)
                    Text(note).textFont(Theme.type.body)
                }
            }
            ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                Label(line, glyph: "circle-x")
                    .textFont(Theme.type.body)
                    .foregroundStyle(Theme.Palette.muted)
            }
            // Side by side when they fit, else stacked with the way on first.
            ViewThatFits(in: .horizontal) {
                HStack(spacing: Theme.Space.s) { actions(order, cannotOpen: cannotOpen) }
                VStack(alignment: .leading, spacing: 10) { actions(order, cannotOpen: cannotOpen) }
            }
            .padding(.top, 8)
        }
        .foregroundStyle(Theme.Palette.text)
        .padding(Theme.Space.l)
        .frame(maxWidth: 640, alignment: .leading)
        // A flat surface with no edge, as every card (design/DECISION.md, Surfaces).
        .background(RoundedRectangle(cornerRadius: Theme.Radius.l, style: .continuous).fill(Theme.Palette.surface))
        .padding(.horizontal, Theme.Space.m)
        .onAppear { focus = PlayerLayout.failureFocus(order) }
    }

    /// The model's status, except that a zap failing before its first frame keeps the spinner while the next zap
    /// takes its place.
    private var shownStatus: PlayerStatus {
        let status = PlayerLayout.status(
            phase: model.playback?.phase, cannotOpen: model.openError != nil,
            firstFrameShown: model.firstFrameMs != nil, waiting: model.waiting, noPick: model.noPick)
        guard zapping, ZapRules.failed(firstFrame: model.firstFrameMs != nil, status: status) else { return status }
        return .waiting(words: false)
    }

    private var waitingText: String {
        PlayerLayout.waitingWords(
            model.playback, notice: model.notice, tryingAgain: model.tryingAgain, findingPick: model.route.waitsForPick,
            nameShown: model.nameShown)
    }

    private var waitingWords: some View {
        Text(waitingText)
            .textFont(Theme.type.callout, relativeTo: .callout)
            .foregroundStyle(.white.opacity(0.8))
    }

    /// The core's quiet "Choose another version" under the stage line: its place is held from the
    /// start, so nothing moves when it shows; hidden, it is neither seen, focused nor read.
    private func another(_ status: PlayerStatus) -> some View {
        let shown = PlayerLayout.offersAnother(model.playback, status: status) && chooseVersion != nil
        return Button(StreamChoice.words.player.chooseAnother) { chooseVersion?() }
            .buttonStyle(PillButtonStyle())
            .fixedSize()
            .opacity(shown ? 1 : 0)
            .disabled(!shown)
            .allowsHitTesting(shown)
            .accessibilityHidden(!shown)
            .onChange(of: shown) { _, now in
                if now { AccessibilityNotification.Announcement(StreamChoice.words.player.chooseAnotherSaid).post() }
            }
    }

    var body: some View {
        let status = shownStatus
        let canChoose = chooseVersion != nil
        switch status {
        case .failed:
            let playback = model.playback
            card(PlayerLayout.failureHeadline(empty: playback?.empty, offer: playback?.offer != nil),
                 lines: PlayerLayout.failureLines(playback?.attempts ?? []),
                 order: PlayerLayout.failureActions(empty: playback?.empty, offer: playback?.offer != nil, kept: kept != nil, canChoose: canChoose))
        case .noPick:
            let empty = PlayerLayout.noPickState(model.versions?.snapshot?.empty, failed: model.versions?.failure != nil)
            card(PlayerLayout.noPickHeadline(empty), lines: [], order: PlayerLayout.noPickActions(empty, canChoose: canChoose, kids: profiles?.snapshot?.current?.kids == true))
        case .cannotOpen:
            card(PlayerLayout.cannotOpenHeadline, lines: [model.openError ?? ""],
                 order: PlayerLayout.cannotOpenActions(canChoose: canChoose), cannotOpen: true)
        case .waiting(let words):
            if let overControls {
                VStack(spacing: 10) {
                    HStack(spacing: 10) {
                        if !spinnerInPlay { ProgressView().tint(.white) }
                        if words { waitingWords.lineLimit(1) }
                    }
                    .allowsHitTesting(false)
                    another(status)
                }
                .padding(.horizontal, Theme.Space.s)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottom)
                .padding(.bottom, overControls)
            } else if LoadingRules.starting(status, firstFrame: model.firstFrameMs != nil) {
                // The start: the title's art filling to the core's progress, the words under it.
                LoadingLayer(
                    name: model.nameShown ? model.route.target.title : "Zap", art: model.loadingArt,
                    progress: model.playback?.start?.progress, ready: model.playback?.phase == "ready",
                    lines: words ? LoadingRules.lines(waitingText, caption: model.playback?.start?.caption) : [],
                    deck: DeckRules.shown(model.playback?.deck, starting: true, zapping: zapping),
                    back: LoadingRules.tv ? nil : back
                ) { another(status) }
                // Each start fills from empty.
                .id(model.route.id)
            } else {
                // A stall after the first frame: the spinner over the paused picture.
                VStack(spacing: 14) {
                    VStack(spacing: 14) {
                        ProgressView().controlSize(.large).tint(.white)
                        if words { waitingWords }
                    }
                    .allowsHitTesting(false)
                    another(status)
                }
            }
        case .none:
            EmptyView()
        }
    }
}
