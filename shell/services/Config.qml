pragma Singleton

import QtQuick
import Quickshell
import Quickshell.Io
import qs.services

QtObject {
	id: root

	property var local: ({})
	readonly property var settings: {
		const live = Yudae.settings || ({});
		return Object.keys(live).length > 0 ? live : root.local;
	}

	function readLocal() {
		try {
			root.local = JSON.parse(root.settingsFile.text());
		} catch (error) {
			root.local = ({});
		}
	}

	readonly property bool greeter: !!Quickshell.env("QS_GREETER_USER")

	property FileView settingsFile: FileView {
		path: root.greeter ? (Paths.profileDir === "" ? "" : Paths.profileDir + "/settings.json") : Paths.cacheDir + "/settings.json"
		watchChanges: true
		printErrors: false
		blockLoading: true

		onLoaded: root.readLocal()
	}

	Component.onCompleted: root.readLocal()

	// window border and shadow live from hyprland, the frame every surface draws
	readonly property var hyprBorder: Yudae.screenBorder || ({})
	readonly property var hyprShadow: Yudae.screenShadow || ({})

	// base surface and ink
	readonly property var surface: settings.surface
	readonly property var surfaceTranslucent: settings.surfaceTranslucent
	readonly property var foreground: settings.foreground
	readonly property var dim: settings.dim
	readonly property var red: settings.red
	readonly property var yellow: settings.yellow
	readonly property var muted: settings.muted
	readonly property var surfaceRaised: settings.surfaceRaised
	readonly property var surfaceHover: settings.surfaceHover
	readonly property var rule: settings.rule
	readonly property var selection: settings.selection || settings.foreground
	readonly property var selectionText: settings.selectionText || settings.surface

	// app kit geometry, window presets and the shared control contract
	readonly property var appHeaderHeight: settings.appHeaderHeight
	readonly property var appRowHeight: settings.appRowHeight
	readonly property var appSidebarWidth: settings.appSidebarWidth
	readonly property var appSidebarWideWidth: settings.appSidebarWideWidth
	readonly property var appSidebarMin: settings.appSidebarMin
	readonly property var appSidebarMax: settings.appSidebarMax
	readonly property var appPadding: settings.appPadding
	readonly property var appPaddingCompact: settings.appPaddingCompact
	readonly property var appPaddingWide: settings.appPaddingWide
	readonly property var appColumn: settings.appColumn
	readonly property var appGap: settings.appGap
	readonly property var appSectionGap: settings.appSectionGap
	readonly property var appControlWidth: settings.appControlWidth
	readonly property var appChipHeight: settings.appChipHeight
	readonly property var appTitleSize: settings.appTitleSize
	readonly property var appHeadingSize: settings.appHeadingSize
	readonly property var appCaptionSize: settings.appCaptionSize
	readonly property var appCompactWidth: settings.appCompactWidth
	readonly property var appWideWidth: settings.appWideWidth
	readonly property var appSmallWidth: settings.appSmallWidth
	readonly property var appSmallHeight: settings.appSmallHeight
	readonly property var appMediumWidth: settings.appMediumWidth
	readonly property var appMediumHeight: settings.appMediumHeight
	readonly property var appLargeWidth: settings.appLargeWidth
	readonly property var appLargeHeight: settings.appLargeHeight
	readonly property var appFloorWidth: settings.appFloorWidth
	readonly property var appFloorHeight: settings.appFloorHeight
	readonly property var appScrim: settings.appScrim
	readonly property var disabledOpacity: settings.disabledOpacity
	readonly property var confirmMs: settings.confirmMs

	// things that are not a widget: font, spacing, workspace morph
	readonly property var workspaceSpacing: settings.workspaceSpacing
	readonly property var workspaceMorphMs: settings.workspaceMorphMs
	readonly property var figureLobes: settings.figureLobes
	readonly property var figureScallop: settings.figureScallop
	readonly property var fontFamily: settings.fontFamily
	readonly property var fontSize: settings.fontSize
	readonly property var valueSample: settings.valueSample
	readonly property var iconSize: settings.iconSize
	readonly property var spacing: settings.spacing
	readonly property var scrollbarWidth: settings.scrollbarWidth
	readonly property var scrollbarHoverWidth: settings.scrollbarHoverWidth
	readonly property var scrollbarMinThumb: settings.scrollbarMinThumb
	readonly property var scrollbarFadeMs: settings.scrollbarFadeMs
	readonly property var scrollbarIdleMs: settings.scrollbarIdleMs
	readonly property var hints: settings.hints
	readonly property var gapsIn: settings.gapsIn
	readonly property var gapsOut: settings.gapsOut

	// tray icons and their menu
	readonly property var trayIconSize: settings.trayIconSize
	readonly property var trayIconGap: settings.trayIconGap
	readonly property var trayGroupSize: settings.trayGroupSize
	readonly property var trayChevronBoost: settings.trayChevronBoost
	readonly property var trayMenuWidth: settings.trayMenuWidth
	readonly property var trayMenuSeparator: settings.trayMenuSeparator

	// the bar itself
	readonly property var barHitPadding: settings.barHitPadding
	readonly property var barStatSpacing: settings.barStatSpacing
	readonly property var barInset: settings.barInset
	readonly property var barPadding: settings.barPadding
	readonly property var barFloating: settings.barFloating
	readonly property var barBorderWidth: settings.barBorderWidth
	readonly property var barSlideMs: settings.barSlideMs
	readonly property var barFullscreenSlide: settings.barFullscreenSlide
	readonly property var clockFormat: settings.clockFormat
	readonly property var borderFallbackWidth: settings.borderFallbackWidth
	readonly property var borderFallbackColor: settings.borderFallbackColor

	// every panel's fade, slide and position
	readonly property var popupCloseDelay: settings.popupCloseDelay
	readonly property var popupFadeMs: settings.popupFadeMs
	readonly property var popupSlideMs: settings.popupSlideMs
	readonly property var barFadeMs: settings.barFadeMs
	readonly property var popupPos: settings.popupPos
	readonly property var popupX: settings.popupX
	readonly property var popupY: settings.popupY
	readonly property var panelPadding: settings.panelPadding
	readonly property var popupBorderWidth: settings.popupBorderWidth
	readonly property var volumeOsdMs: settings.volumeOsdMs

	// the tooltip body
	readonly property var tooltipOffsetX: settings.tooltipOffsetX
	readonly property var tooltipGap: settings.tooltipGap
	readonly property var tooltipGapRight: settings.tooltipGapRight
	readonly property var tooltipHang: settings.tooltipHang

	// nerd font glyphs
	readonly property var iconClose: settings.iconClose
	readonly property var iconCpu: settings.iconCpu
	readonly property var iconChevron: settings.iconChevron
	readonly property var iconMemory: settings.iconMemory
	readonly property var iconBell: settings.iconBell
	readonly property var iconDown: settings.iconDown
	readonly property var iconUp: settings.iconUp
	readonly property var iconRight: settings.iconRight
	readonly property var iconGithub: settings.iconGithub
	readonly property var iconVolumeLow: settings.iconVolumeLow
	readonly property var iconVolumeMid: settings.iconVolumeMid
	readonly property var iconVolumeHigh: settings.iconVolumeHigh
	readonly property var iconPlay: settings.iconPlay
	readonly property var iconPause: settings.iconPause
	readonly property var iconApp: settings.iconApp
	readonly property var iconOutput: settings.iconOutput
	readonly property var iconInput: settings.iconInput
	readonly property var iconPrev: settings.iconPrev
	readonly property var iconNext: settings.iconNext
	readonly property var iconDisplay: settings.iconDisplay
	readonly property var iconPowerPlug: settings.iconPowerPlug
	readonly property var iconBatteryFull: settings.iconBatteryFull
	readonly property var iconBatteryHigh: settings.iconBatteryHigh
	readonly property var iconBatteryMid: settings.iconBatteryMid
	readonly property var iconBatteryLow: settings.iconBatteryLow
	readonly property var iconBatteryAlert: settings.iconBatteryAlert
	readonly property var iconBatteryCharge: settings.iconBatteryCharge
	readonly property var iconAwake: settings.iconAwake
	readonly property var iconAwakeOff: settings.iconAwakeOff
	readonly property var iconAwakeAuto: settings.iconAwakeAuto
	readonly property var iconAwakeOn: settings.iconAwakeOn
	readonly property var iconSun: settings.iconSun
	readonly property var iconMoon: settings.iconMoon
	readonly property var iconWifi1: settings.iconWifi1
	readonly property var iconWifi2: settings.iconWifi2
	readonly property var iconWifi3: settings.iconWifi3
	readonly property var iconWifi4: settings.iconWifi4
	readonly property var iconWifiOff: settings.iconWifiOff
	readonly property var iconEthernet: settings.iconEthernet
	readonly property var iconUser: settings.iconUser
	readonly property var iconEye: settings.iconEye
	readonly property var iconEyeOff: settings.iconEyeOff
	readonly property var iconSearch: settings.iconSearch
	readonly property var iconRefresh: settings.iconRefresh
	readonly property var iconMonitor: settings.iconMonitor
	readonly property var iconPuzzle: settings.iconPuzzle
	readonly property var iconStar: settings.iconStar
	readonly property var iconSettings: settings.iconSettings
	readonly property var iconAppearance: settings.iconAppearance
	readonly property var iconBar: settings.iconBar
	readonly property var iconWallpaper: settings.iconWallpaper
	readonly property var iconPanels: settings.iconPanels
	readonly property var iconSpacer: settings.iconSpacer
	readonly property var iconPowerOff: settings.iconPowerOff
	readonly property var iconReboot: settings.iconReboot
	readonly property var iconAgent: settings.iconAgent
	readonly property var iconWorkspaces: settings.iconWorkspaces
	readonly property var iconReturn: settings.iconReturn
	readonly property var iconPencil: settings.iconPencil
	readonly property var iconKeyboard: settings.iconKeyboard
	readonly property var iconVm: settings.iconVm
	readonly property var iconVpn: settings.iconVpn
	readonly property var iconRemove: settings.iconRemove
	readonly property var iconWarning: settings.iconWarning
	readonly property var iconMenu: settings.iconMenu
	readonly property var iconMore: settings.iconMore
	readonly property var iconLock: settings.iconLock

	// cpu and process list
	readonly property var cpuBase: settings.cpuBase
	readonly property var cpuCore: settings.cpuCore
	readonly property var cpuIdle: settings.cpuIdle
	readonly property var cpuTooltipWidth: settings.cpuTooltipWidth
	readonly property var cpuGraphHeight: settings.cpuGraphHeight
	readonly property var cpuBarsHeight: settings.cpuBarsHeight
	readonly property var cpuDotPitch: settings.cpuDotPitch
	readonly property var cpuOverviewTitle: settings.cpuOverviewTitle
	readonly property var cpuTopCount: settings.cpuTopCount
	readonly property var topProcessTitle: settings.topProcessTitle
	readonly property var procRowHeight: settings.procRowHeight
	readonly property var procsGap: settings.procsGap
	readonly property var procSearchHint: settings.procSearchHint
	readonly property var procSearchPadding: settings.procSearchPadding
	readonly property var procSearchMinWidth: settings.procSearchMinWidth
	readonly property var procHintKey: settings.procHintKey
	readonly property var procKillKey: settings.procKillKey

	// memory bars and tooltip
	readonly property var memoryBase: settings.memoryBase
	readonly property var memoryFree: settings.memoryFree
	readonly property var memorySwap: settings.memorySwap
	readonly property var memorySeparator: settings.memorySeparator
	readonly property var memoryVizHeight: settings.memoryVizHeight
	readonly property var memoryTooltipWidth: settings.memoryTooltipWidth
	readonly property var memoryTopCount: settings.memoryTopCount

	// volume mixer
	readonly property var mixerWidth: settings.mixerWidth
	readonly property var mixerChannelGap: settings.mixerChannelGap
	readonly property var mixerFaderThickness: settings.mixerFaderThickness
	readonly property var mixerIconSize: settings.mixerIconSize
	readonly property var mixerListGap: settings.mixerListGap
	readonly property var mixerMaxVolume: settings.mixerMaxVolume
	readonly property var mixerStepCount: settings.mixerStepCount
	readonly property var mixerStep: settings.mixerStep
	readonly property var mixerShiftStep: settings.mixerShiftStep
	readonly property var mixerPendingMs: settings.mixerPendingMs

	// now playing
	readonly property var mediaTooltipWidth: settings.mediaTooltipWidth
	readonly property var mediaArtHeight: settings.mediaArtHeight
	readonly property var mediaTitleSize: settings.mediaTitleSize
	readonly property var mediaRowGap: settings.mediaRowGap
	readonly property var mediaButtonGlyphSize: settings.mediaButtonGlyphSize
	readonly property var mediaButtonGap: settings.mediaButtonGap
	readonly property var mediaLineGap: settings.mediaLineGap
	readonly property var mediaEmpty: settings.mediaEmpty

	// launcher box
	readonly property var launcherWidth: settings.launcherWidth
	readonly property var launcherPadding: settings.launcherPadding
	readonly property var launcherGap: settings.launcherGap
	readonly property var launcherInputHeight: settings.launcherInputHeight
	readonly property var launcherRowHeight: settings.launcherRowHeight
	readonly property var launcherFontSize: settings.launcherFontSize
	readonly property var launcherIconSize: settings.launcherIconSize
	readonly property var launcherIconSlot: settings.launcherIconSlot
	readonly property var launcherTextGap: settings.launcherTextGap
	readonly property var launcherHintShade: settings.launcherHintShade
	readonly property var launcherPrompt: settings.launcherPrompt
	readonly property var launcherCopyHint: settings.launcherCopyHint
	readonly property var launcherRows: settings.launcherRows
	readonly property var launcherEmpty: settings.launcherEmpty
	readonly property var launcherClipTimeFormat: settings.launcherClipTimeFormat
	readonly property var launcherSpotlight: settings.launcherSpotlight
	readonly property var launcherSpotlightWidth: settings.launcherSpotlightWidth
	readonly property var launcherSpotlightInputHeight: settings.launcherSpotlightInputHeight
	readonly property var launcherSpotlightQuerySize: settings.launcherSpotlightQuerySize
	readonly property var launcherSpotlightFontSize: settings.launcherSpotlightFontSize
	readonly property var launcherSpotlightTop: settings.launcherSpotlightTop
	readonly property var launcherGrid: settings.launcherGrid
	readonly property var launcherGridColumns: settings.launcherGridColumns
	readonly property var launcherGridRows: settings.launcherGridRows
	readonly property var launcherGridCell: settings.launcherGridCell
	readonly property var launcherGridCellHeight: settings.launcherGridCellHeight
	readonly property var launcherGridIconSize: settings.launcherGridIconSize
	readonly property var launcherGridLabelSize: settings.launcherGridLabelSize
	readonly property var launcherMove: settings.launcherMove
	readonly property var launcherIconActive: settings.launcherIconActive

	// wallpaper picker
	readonly property var wallpaperTransitionMs: settings.wallpaperTransitionMs
	readonly property var wallpaperEmpty: settings.wallpaperEmpty
	readonly property var wallpaperPickerWidth: settings.wallpaperPickerWidth
	readonly property var wallpaperTilt: settings.wallpaperTilt
	readonly property var wallpaperBackdropBlur: settings.wallpaperBackdropBlur
	readonly property var wallpaperBackdropDim: settings.wallpaperBackdropDim
	readonly property var wallpaperPreviewRatio: settings.wallpaperPreviewRatio
	readonly property var wallpaperNameSize: settings.wallpaperNameSize
	readonly property var themeEmpty: settings.themeEmpty
	readonly property var wallpaperPickerPadding: settings.wallpaperPickerPadding
	readonly property var wallpaperRingWidth: settings.wallpaperRingWidth
	readonly property var wallpaperMarkSize: settings.wallpaperMarkSize
	readonly property var wallpaperFadeMs: settings.wallpaperFadeMs
	readonly property var wallpaperScrim: settings.wallpaperScrim
	readonly property var wallpaperScrimMs: settings.wallpaperScrimMs
	readonly property var wallpaperSceneSettleMs: settings.wallpaperSceneSettleMs
	readonly property var wallpaperSceneEaseMs: settings.wallpaperSceneEaseMs
	readonly property var wallpaperLockLoop: settings.wallpaperLockLoop
	readonly property var wallpaperSceneTint: settings.wallpaperSceneTint
	readonly property var wallpaperSceneBloom: settings.wallpaperSceneBloom
	readonly property var wallpaperSceneGlow: settings.wallpaperSceneGlow

	// window switcher
	readonly property var windowsGridCell: settings.windowsGridCell
	readonly property var windowsRowMargin: settings.windowsRowMargin
	readonly property var windowsHighlightSize: settings.windowsHighlightSize
	readonly property var windowsLabelGap: settings.windowsLabelGap
	readonly property var windowStepMs: settings.windowStepMs
	readonly property var windowsIconSize: settings.windowsIconSize
	readonly property var windowsTitleSize: settings.windowsTitleSize

	// power menu and battery
	readonly property var powerActions: settings.powerActions
	readonly property var powerCellSize: settings.powerCellSize
	readonly property var powerIconSize: settings.powerIconSize
	readonly property var powerHighlightSize: settings.powerHighlightSize
	readonly property var powerLabelSize: settings.powerLabelSize
	readonly property var powerTooltipWidth: settings.powerTooltipWidth
	readonly property var powerDemo: settings.powerDemo
	readonly property var powerFlowHeight: settings.powerFlowHeight
	readonly property var powerGovernorTitle: settings.powerGovernorTitle
	readonly property var powerAwakeOff: settings.powerAwakeOff
	readonly property var powerAwakeAuto: settings.powerAwakeAuto
	readonly property var powerAwakeOn: settings.powerAwakeOn

	// pill switch
	readonly property var rowHeight: settings.rowHeight
	readonly property var rowInset: settings.rowInset
	readonly property var toggleHeight: settings.toggleHeight !== undefined ? settings.toggleHeight : root.rowHeight - 2 * root.rowInset
	readonly property var togglePadding: settings.togglePadding
	readonly property var toggleLabelPad: settings.toggleLabelPad
	readonly property var toggleFontSize: settings.toggleFontSize
	readonly property var toggleEmpty: settings.toggleEmpty
	readonly property var toggleTrack: settings.toggleTrack
	readonly property var toggleHover: settings.toggleHover
	readonly property var toggleLabelInk: settings.toggleLabelInk
	readonly property var toggleFaded: settings.toggleFaded
	readonly property var toggleMs: settings.toggleMs

	readonly property var lupaBoxPadding: settings.lupaBoxPadding
	readonly property var lupaPillCount: settings.lupaPillCount
	readonly property var lupaPillWidth: settings.lupaPillWidth
	readonly property var lupaPillGap: settings.lupaPillGap
	readonly property var lupaPillMinHeight: settings.lupaPillMinHeight
	readonly property var lupaPillMaxHeight: settings.lupaPillMaxHeight
	readonly property var lupaPillMs: settings.lupaPillMs
	readonly property var lupaPillRipple: settings.lupaPillRipple
	readonly property var lupaPillRippleMs: settings.lupaPillRippleMs
	readonly property var lupaPillMorphMs: settings.lupaPillMorphMs
	readonly property var lupaIdleMinHeight: settings.lupaIdleMinHeight
	readonly property var lupaIdleMaxHeight: settings.lupaIdleMaxHeight
	readonly property var lupaIdleBreathMs: settings.lupaIdleBreathMs
	readonly property var lupaIdleMinOpacity: settings.lupaIdleMinOpacity
	readonly property var lupaThinkSize: settings.lupaThinkSize
	readonly property var lupaThinkCount: settings.lupaThinkCount
	readonly property var lupaThinkRingWidth: settings.lupaThinkRingWidth
	readonly property var lupaThinkBackWidth: settings.lupaThinkBackWidth
	readonly property var lupaThinkBackOpacity: settings.lupaThinkBackOpacity
	readonly property var lupaThinkMs: settings.lupaThinkMs
	readonly property var lupaThinkMorphMs: settings.lupaThinkMorphMs
	readonly property var lupaThinkMorphScale: settings.lupaThinkMorphScale
	readonly property var lupaToolProximity: settings.lupaToolProximity
	readonly property var lupaToolHideDelayMs: settings.lupaToolHideDelayMs
	readonly property var lupaToolRevealMs: settings.lupaToolRevealMs
	readonly property var lupaToolGap: settings.lupaToolGap
	readonly property var lupaToolSideGap: settings.lupaToolSideGap
	readonly property var lupaToolHiddenShift: settings.lupaToolHiddenShift
	readonly property var lupaToolHiddenScale: settings.lupaToolHiddenScale
	readonly property var lupaToolIconSize: settings.lupaToolIconSize
	readonly property var lupaTypingIdleMs: settings.lupaTypingIdleMs
	readonly property var lupaTypeWidth: settings.lupaTypeWidth
	readonly property var lupaTypeLabel: settings.lupaTypeLabel
	readonly property var lupaTypePrompt: settings.lupaTypePrompt
	readonly property var lupaConfirmYes: settings.lupaConfirmYes
	readonly property var lupaConfirmNo: settings.lupaConfirmNo
	readonly property var lupaConfirmTickMs: settings.lupaConfirmTickMs
	readonly property var lupaActionClick: settings.lupaActionClick
	readonly property var lupaActionHover: settings.lupaActionHover
	readonly property var lupaActionType: settings.lupaActionType
	readonly property var lupaActionDrag: settings.lupaActionDrag
	readonly property var lupaActionWait: settings.lupaActionWait
	readonly property var lupaActionBlocked: settings.lupaActionBlocked
	readonly property var lupaCursorSize: settings.lupaCursorSize
	readonly property var lupaCursorHotspot: settings.lupaCursorHotspot
	readonly property var lupaCursorExtents: settings.lupaCursorExtents
	readonly property var lupaCursorLabelWidth: settings.lupaCursorLabelWidth
	readonly property var lupaTrailCount: settings.lupaTrailCount
	readonly property var lupaTrailBreak: settings.lupaTrailBreak
	readonly property var lupaTrailWidth: settings.lupaTrailWidth
	readonly property var lupaTrailOpacity: settings.lupaTrailOpacity
	readonly property var lupaInkWidth: settings.lupaInkWidth
	readonly property var lupaInkPointsMax: settings.lupaInkPointsMax
	readonly property var lupaInkFadeMs: settings.lupaInkFadeMs
	readonly property var lupaInkFadedOpacity: settings.lupaInkFadedOpacity
	readonly property var lupaBubbleGap: settings.lupaBubbleGap
	readonly property var lupaBubbleEdge: settings.lupaBubbleEdge
	readonly property var lupaBubbleCharMs: settings.lupaBubbleCharMs
	readonly property var lupaBubbleStatusBaseMs: settings.lupaBubbleStatusBaseMs
	readonly property var lupaBubbleSayBaseMs: settings.lupaBubbleSayBaseMs
	readonly property var lupaBubbleHoldPerCharMs: settings.lupaBubbleHoldPerCharMs
	readonly property var lupaBubbleFadeMs: settings.lupaBubbleFadeMs
	readonly property var lupaBubbleFollowMs: settings.lupaBubbleFollowMs
	readonly property var lupaBubbleGrowMs: settings.lupaBubbleGrowMs
	readonly property var lupaBubbleGrowExtra: settings.lupaBubbleGrowExtra
	readonly property var lupaBubbleSeenMax: settings.lupaBubbleSeenMax
	readonly property var lupaMemoryLabel: settings.lupaMemoryLabel
	readonly property var lupaMemoryTitle: settings.lupaMemoryTitle
	readonly property var lupaMemoryLearning: settings.lupaMemoryLearning
	readonly property var lupaMemoryPaused: settings.lupaMemoryPaused
	readonly property var lupaMemoryEmpty: settings.lupaMemoryEmpty
	readonly property var lupaMemoryExport: settings.lupaMemoryExport
	readonly property var lupaMemoryExported: settings.lupaMemoryExported
	readonly property var lupaMemoryForget: settings.lupaMemoryForget
	readonly property var lupaMemoryForgetAll: settings.lupaMemoryForgetAll
	readonly property var lupaMemoryForgetAllConfirm: settings.lupaMemoryForgetAllConfirm
	readonly property var lupaMemoryCancel: settings.lupaMemoryCancel
	readonly property var lupaMemoryItem: settings.lupaMemoryItem
	readonly property var lupaMemoryItems: settings.lupaMemoryItems
	readonly property var lupaMemoryKindFact: settings.lupaMemoryKindFact
	readonly property var lupaMemoryKindPreference: settings.lupaMemoryKindPreference
	readonly property var lupaMemoryKindNote: settings.lupaMemoryKindNote
	readonly property var lupaMemoryWidth: settings.lupaMemoryWidth
	readonly property var lupaMemoryListHeight: settings.lupaMemoryListHeight
	readonly property var lupaMemoryEmptyHeight: settings.lupaMemoryEmptyHeight
	readonly property var lupaMemoryNoteMs: settings.lupaMemoryNoteMs
	readonly property var textPillTextSize: settings.textPillTextSize
	readonly property var textPillPaddingX: settings.textPillPaddingX
	readonly property var textPillPaddingY: settings.textPillPaddingY
	readonly property var textPillRadius: settings.textPillRadius
	readonly property var textPillMaxWidth: settings.textPillMaxWidth
	readonly property var textPillSmallTextSize: settings.textPillSmallTextSize
	readonly property var textPillSmallPaddingX: settings.textPillSmallPaddingX
	readonly property var textPillSmallPaddingY: settings.textPillSmallPaddingY
	readonly property var textPillSmallRadius: settings.textPillSmallRadius
	readonly property var textPillShadowBlur: settings.textPillShadowBlur
	readonly property var textPillShadowOpacity: settings.textPillShadowOpacity
	readonly property var textPillShadowY: settings.textPillShadowY

	// lock screen
	readonly property var lockAfterMinutes: settings.lockAfterMinutes
	readonly property var lockSleepAfterMinutes: settings.lockSleepAfterMinutes
	readonly property var lockIdleSeconds: settings.lockIdleSeconds
	readonly property var lockHourFormat: settings.lockHourFormat
	readonly property var lockMinuteFormat: settings.lockMinuteFormat
	readonly property var lockMeridiemFormat: settings.lockMeridiemFormat
	readonly property var lockWeekdayFormat: settings.lockWeekdayFormat
	readonly property var lockMonthFormat: settings.lockMonthFormat
	readonly property var lockClockSize: settings.lockClockSize
	readonly property var lockDateSize: settings.lockDateSize
	readonly property var lockCardWidth: settings.lockCardWidth
	readonly property var lockFieldHeight: settings.lockFieldHeight
	readonly property var lockCellSize: settings.lockCellSize
	readonly property var lockMenuRowHeight: settings.lockMenuRowHeight
	readonly property var lockMenuTextSize: settings.lockMenuTextSize
	readonly property var lockFadeMs: settings.lockFadeMs
	readonly property var lockHandoffMs: settings.lockHandoffMs
	readonly property var lockCooldownMs: settings.lockCooldownMs
	readonly property var lockPamService: settings.lockPamService
	readonly property var lockWrongText: settings.lockWrongText
	readonly property var lockPamError: settings.lockPamError
	readonly property var lockUnlockHint: settings.lockUnlockHint

	// calendar, meters and the life dial
	readonly property var calendarCellWidth: settings.calendarCellWidth
	readonly property var calendarCellHeight: settings.calendarCellHeight
	readonly property var calendarRows: settings.calendarRows
	readonly property var calendarWeekStart: settings.calendarWeekStart
	readonly property var calendarCursorBorder: settings.calendarCursorBorder
	readonly property var calendarBase: settings.calendarBase
	readonly property var calendarIconDay: settings.calendarIconDay
	readonly property var calendarIconMonth: settings.calendarIconMonth
	readonly property var calendarIconYear: settings.calendarIconYear
	readonly property var calendarIconLife: settings.calendarIconLife
	readonly property var calendarMonthSize: settings.calendarMonthSize
	readonly property var calendarTitleGap: settings.calendarTitleGap
	readonly property var calendarWeekdaySize: settings.calendarWeekdaySize
	readonly property var calendarDaySize: settings.calendarDaySize
	readonly property var calendarArrowSize: settings.calendarArrowSize
	readonly property var calendarArrowGap: settings.calendarArrowGap
	readonly property var calendarGap: settings.calendarGap
	readonly property var calendarMeterHeight: settings.calendarMeterHeight
	readonly property var calendarMeterRow: settings.calendarMeterRow
	readonly property var calendarMeterGap: settings.calendarMeterGap
	readonly property var calendarMeterLabelSize: settings.calendarMeterLabelSize
	readonly property var calendarMeterValueSize: settings.calendarMeterValueSize
	readonly property var calendarMeterLabelWidth: settings.calendarMeterLabelWidth
	readonly property var calendarMeterValueWidth: settings.calendarMeterValueWidth
	readonly property var calendarDialSize: settings.calendarDialSize
	readonly property var calendarDialRingWidth: settings.calendarDialRingWidth
	readonly property var calendarDialGlyphSize: settings.calendarDialGlyphSize
	readonly property var calendarDialMoonLift: settings.calendarDialMoonLift
	readonly property var calendarDialDayStart: settings.calendarDialDayStart
	readonly property var calendarDialDayEnd: settings.calendarDialDayEnd
	readonly property var calendarDialNight: settings.calendarDialNight
	readonly property var calendarDialRed: settings.calendarDialRed
	readonly property var calendarDialOrange: settings.calendarDialOrange
	readonly property var calendarDialYellow: settings.calendarDialYellow
	readonly property var calendarDialCream: settings.calendarDialCream
	readonly property var calendarDialNoon: settings.calendarDialNoon
	readonly property var calendarDialDay: settings.calendarDialDay

	// weather card and its code table
	readonly property var weatherIcon: settings.weatherIcon
	readonly property var weatherLoadingIcon: settings.weatherLoadingIcon
	readonly property var weatherBase: settings.weatherBase
	readonly property var weatherCardWidth: settings.weatherCardWidth
	readonly property var weatherCardGap: settings.weatherCardGap
	readonly property var weatherCardHeaderGap: settings.weatherCardHeaderGap
	readonly property var weatherHeroGlyphSize: settings.weatherHeroGlyphSize
	readonly property var weatherHeroTempSize: settings.weatherHeroTempSize
	readonly property var weatherHeroUnitSize: settings.weatherHeroUnitSize
	readonly property var weatherHeroUnitTop: settings.weatherHeroUnitTop
	readonly property var weatherHeroLabelSize: settings.weatherHeroLabelSize
	readonly property var weatherHeroValueSize: settings.weatherHeroValueSize
	readonly property var weatherDayGlyphSize: settings.weatherDayGlyphSize
	readonly property var weatherDayLabelSize: settings.weatherDayLabelSize
	readonly property var weatherDayTempSize: settings.weatherDayTempSize
	readonly property var weatherDayGap: settings.weatherDayGap
	readonly property var weatherPlaceSize: settings.weatherPlaceSize
	readonly property var weatherIconLeft: settings.weatherIconLeft
	readonly property var weatherIconRight: settings.weatherIconRight
	readonly property var weatherIconAdd: settings.weatherIconAdd

	// notification toasts
	readonly property var notifyScale: settings.notifyScale
	readonly property var notifyWidth: settings.notifyWidth
	readonly property var notifyPadding: settings.notifyPadding
	readonly property var notifyPaddingY: settings.notifyPaddingY
	readonly property var notifyRowHeight: settings.notifyRowHeight
	readonly property var notifyRowPadding: settings.notifyRowPadding
	readonly property var notifySlot: settings.notifySlot
	readonly property var notifySlotGap: settings.notifySlotGap
	readonly property var notifyBellSize: settings.notifyBellSize
	readonly property var notifyAppFontSize: settings.notifyAppFontSize
	readonly property var notifyVisibleRows: settings.notifyVisibleRows
	readonly property var notifyGoneOpacity: settings.notifyGoneOpacity
	readonly property var notifyEmpty: settings.notifyEmpty
	readonly property var notifyTimeout: settings.notifyTimeout
	readonly property var notifyDismissKey: settings.notifyDismissKey
	readonly property var notifyClearKey: settings.notifyClearKey

	readonly property var liquidInMs: settings.liquidInMs
	readonly property var liquidOutMs: settings.liquidOutMs
	readonly property var liquidSlope: settings.liquidSlope
	readonly property var liquidIconBox: settings.liquidIconBox
	readonly property var liquidRadius: settings.liquidRadius

	// contribution graph
	readonly property var contribBase: settings.contribBase
	readonly property var contribEmpty: settings.contribEmpty
	readonly property var contribWeeks: settings.contribWeeks
	readonly property var contribCell: settings.contribCell
	readonly property var contribGap: settings.contribGap
	readonly property var contribTooltipWidth: settings.contribTooltipWidth
	readonly property var contribRefreshHint: settings.contribRefreshHint
	readonly property var contribFetchHint: settings.contribFetchHint
	readonly property var contribAvatar: settings.contribAvatar

	// display panel
	readonly property var stepBarHeight: settings.stepBarHeight
	readonly property var stepBarMs: settings.stepBarMs
	readonly property var stepBarGap: settings.stepBarGap
	readonly property var stepBarLensPad: settings.stepBarLensPad
	readonly property var stepBarGlyphSize: settings.stepBarGlyphSize
	readonly property var stepBarKnobWidth: settings.stepBarKnobWidth
	readonly property var stepBarDot: settings.stepBarDot
	readonly property var stepBarDotGap: settings.stepBarDotGap
	readonly property var stepBarGlyphShade: settings.stepBarGlyphShade
	readonly property var stepBarGlyphFill: settings.stepBarGlyphFill
	readonly property var stepBarGlyphTick: settings.stepBarGlyphTick
	// network and speed test
	readonly property var networkIdle: settings.networkIdle
	readonly property var networkGraphHeight: settings.networkGraphHeight
	readonly property var networkGraphGap: settings.networkGraphGap
	readonly property var networkTooltipWidth: settings.networkTooltipWidth
	readonly property var networkDropdownRows: settings.networkDropdownRows
	readonly property var networkRowGap: settings.networkRowGap
	readonly property var networkBarCount: settings.networkBarCount
	readonly property var networkBarWidth: settings.networkBarWidth
	readonly property var networkBarGap: settings.networkBarGap
	readonly property var networkBarStep: settings.networkBarStep
	readonly property var networkBarsOff: settings.networkBarsOff
	readonly property var networkSpeedCancelKey: settings.networkSpeedCancelKey
	readonly property var networkSpeedNone: settings.networkSpeedNone
	readonly property var networkSpeedUnit: settings.networkSpeedUnit
	readonly property var networkSpeedTestingDown: settings.networkSpeedTestingDown
	readonly property var networkSpeedTestingUp: settings.networkSpeedTestingUp
	readonly property var speedGaugeSize: settings.speedGaugeSize
	readonly property var speedRingSegs: settings.speedRingSegs
	readonly property var speedRingWidth: settings.speedRingWidth
	readonly property var speedRingGap: settings.speedRingGap
	readonly property var speedValueSize: settings.speedValueSize
	readonly property var speedUnitSize: settings.speedUnitSize
	readonly property var speedArrowSize: settings.speedArrowSize
	readonly property var speedArrowGap: settings.speedArrowGap
	readonly property var speedNeedleBase: settings.speedNeedleBase
	readonly property var speedNeedleMs: settings.speedNeedleMs
	readonly property var speedNeedleLen: settings.speedNeedleLen
	readonly property var speedNeedleWidth: settings.speedNeedleWidth
	readonly property var networkTitle: settings.networkTitle
	readonly property var networkWiredNothing: settings.networkWiredNothing
	readonly property var networkPasswordHint: settings.networkPasswordHint
	readonly property var networkWifiLabel: settings.networkWifiLabel
	readonly property var networkEthernetLabel: settings.networkEthernetLabel
	readonly property var networkWifiIdle: settings.networkWifiIdle
	readonly property var networkWifiConnecting: settings.networkWifiConnecting
	readonly property var networkOtherLabel: settings.networkOtherLabel
	readonly property var networkWifiOff: settings.networkWifiOff

	// agent panel
	readonly property var agentFaceSize: settings.agentFaceSize
	readonly property var agentMorphMs: settings.agentMorphMs
	readonly property var agentBlinkOpenMs: settings.agentBlinkOpenMs
	readonly property var agentBlinkCloseMs: settings.agentBlinkCloseMs
	readonly property var agentOpenMs: settings.agentOpenMs
	readonly property var agentSpinMs: settings.agentSpinMs
	readonly property var agentPanelWidth: settings.agentPanelWidth
	readonly property var agentRingSize: settings.agentRingSize
	readonly property var agentRingWidth: settings.agentRingWidth
	readonly property var agentRingGap: settings.agentRingGap
	readonly property var agentRingWarnPercent: settings.agentRingWarnPercent
	readonly property var agentRingAlarmPercent: settings.agentRingAlarmPercent
	readonly property var agentIdleText: settings.agentIdleText
	readonly property var agentWorkingText: settings.agentWorkingText
	readonly property var agentBlockedText: settings.agentBlockedText
	readonly property var agentErrorText: settings.agentErrorText
	readonly property var agentPanelTitle: settings.agentPanelTitle
	readonly property var agentTasksTitle: settings.agentTasksTitle
	readonly property var agentDoneTitle: settings.agentDoneTitle
	readonly property var agentIconQuestion: settings.agentIconQuestion
	readonly property var agentIconDone: settings.agentIconDone
	readonly property var agentIconClose: settings.agentIconClose
	readonly property var agentPlanTitle: settings.agentPlanTitle
	readonly property var agentPlanName: settings.agentPlanName
	readonly property var agentPlanIcon: settings.agentPlanIcon

	// tailscale
	readonly property var tailscalePanelWidth: settings.tailscalePanelWidth
	readonly property var tailscaleAvatar: settings.tailscaleAvatar
	readonly property var tailscaleOnline: settings.tailscaleOnline
	readonly property var tailscaleWaveMs: settings.tailscaleWaveMs
	readonly property var tailscaleLoginHeight: settings.tailscaleLoginHeight

	readonly property var icons: ({
		app: root.iconApp,
		add: root.weatherIconAdd,
		agent: root.iconAgent,
		tray: root.iconChevron,
		workspaces: root.iconWorkspaces,
		check: root.launcherIconActive,
		menu: root.iconMenu,
		enter: root.iconReturn,
		type: root.iconKeyboard,
		"nf-md-pencil": root.iconPencil,
		more: root.iconMore,
		remove: root.iconRemove,
		vm: root.iconVm,
		vpn: root.iconVpn,
		warning: root.iconWarning,
		settings: root.iconSettings,
		search: root.iconSearch,
		refresh: root.iconRefresh,
		monitor: root.iconMonitor,
		puzzle: root.iconPuzzle,
		star: root.iconStar,
		appearance: root.iconAppearance,
		bar: root.iconBar,
		wallpaper: root.iconWallpaper,
		panels: root.iconPanels,
		spacer: root.iconSpacer,
		awake: root.iconAwake,
		awakeAuto: root.iconAwakeAuto,
		awakeOff: root.iconAwakeOff,
		awakeOn: root.iconAwakeOn,
		batteryAlert: root.iconBatteryAlert,
		batteryCharge: root.iconBatteryCharge,
		batteryFull: root.iconBatteryFull,
		batteryHigh: root.iconBatteryHigh,
		batteryLow: root.iconBatteryLow,
		batteryMid: root.iconBatteryMid,
		bell: root.iconBell,
		chevron: root.iconChevron,
		close: root.iconClose,
		cpu: root.iconCpu,
		day: root.calendarIconDay,
		display: root.iconDisplay,
		ethernet: root.iconEthernet,
		eye: root.iconEye,
		user: root.iconUser,
		eyeOff: root.iconEyeOff,
		lock: root.iconLock,
		powerOff: root.iconPowerOff,
		reboot: root.iconReboot,
		wifi1: root.iconWifi1,
		wifi2: root.iconWifi2,
		wifi3: root.iconWifi3,
		wifi4: root.iconWifi4,
		wifiOff: root.iconWifiOff,
		down: root.iconDown,
		github: root.iconGithub,
		input: root.iconInput,
		life: root.calendarIconLife,
		memory: root.iconMemory,
		month: root.calendarIconMonth,
		moon: root.iconMoon,
		next: root.iconNext,
		output: root.iconOutput,
		pause: root.iconPause,
		play: root.iconPlay,
		powerPlug: root.iconPowerPlug,
		prev: root.iconPrev,
		right: root.iconRight,
		sun: root.iconSun,
		up: root.iconUp,
		volumeHigh: root.iconVolumeHigh,
		volumeLow: root.iconVolumeLow,
		volumeMid: root.iconVolumeMid,
		weather: root.weatherIcon,
		weatherAdd: root.weatherIconAdd,
		weatherLeft: root.weatherIconLeft,
		weatherLoading: root.weatherLoadingIcon,
		weatherRight: root.weatherIconRight,
		year: root.calendarIconYear
	})

	function wifiGlyph(bars) {
		return root["iconWifi" + Math.max(1, Math.min(4, bars || 1))];
	}

	function glyph(name) {
		return root.icons[name] || "";
	}
}
