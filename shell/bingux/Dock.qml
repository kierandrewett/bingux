import QtQuick
import QtQuick.Layouts
import QtQuick.Controls
import QtQuick.Effects
import QtCore
import QtQml.Models
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import Bingux.Wayland
import Quickshell.Widgets
import "MediaMatch.js" as MediaMatch
import "SteamApplications.js" as SteamApplications
import "DesktopLayout.js" as DesktopLayout
import "DockFolders.js" as DockFolders

PanelWindow {
    id: root
    // Compile menu code once, on first use. Each opened menu belongs to its
    // button, so removing a dock group also destroys its menu and delegates.
    property var appMenuComponent: null
    function createAppMenu(button, icon) {
        if (!appMenuComponent)
            appMenuComponent = Qt.createComponent("DockAppMenu.qml");
        if (appMenuComponent.status !== Component.Ready) {
            console.warn("Dock menu failed to load:", appMenuComponent.errorString());
            if (appMenuComponent.status === Component.Error)
                appMenuComponent = null;
            return null;
        }
        return appMenuComponent.createObject(button, {
                "dock": root,
                "button": button,
                "appIcon": icon
            });
    }
    readonly property var folderPopup: folderPopupLoader.item
    signal applicationInteracted

    readonly property real popupAnchorTop: (screen ? screen.height : 0) - height - margins.bottom + dockSurface.y
    readonly property alias editSurface: dockSurface
    readonly property alias widgetHost: dockWidgets
    readonly property var preferences: DesktopEditing.desktop
    readonly property int preferredIconSize: preferences.dockSize || 56
    readonly property int minimumIconSize: 32
    property int effectiveIconSize: preferredIconSize
    function iconSizeForWidth(width, itemCount, pinnedCount, preferredSize) {
        if (itemCount < 1 || width <= 0)
            return preferredSize;

        // The dock surface has 8px of padding on each side, plus the
        // inter-item gaps and the pinned/running section gap. Keep the saved
        // preference as the ceiling and reduce it only when the current
        // screen cannot fit the complete row.
        const fixedWidth = Math.max(0, itemCount - 1) * Theme.spaceSmall + (pinnedCount > 0 && pinnedCount < itemCount ? Theme.padding : 0) + 16;
        const availableItemWidth = width - Theme.padding * 2 - fixedWidth;
        return Math.max(minimumIconSize, Math.min(preferredSize, Math.floor(availableItemWidth / itemCount - 16)));
    }
    readonly property int iconSize: effectiveIconSize
    readonly property int itemSize: iconSize + 16
    required property var settings
    property var notifications: []
    readonly property var notificationIndex: MediaMatch.notificationIndex(notifications)
    property var notificationStore: null
    property var activity: DockActivity {
    }
    property var appGroups: []
    property var folderMemberGroups: ({})
    readonly property var folders: preferences.dockFolders || []
    // The prune waits a turn: while `folders` changes, the properties that
    // depend on the same save have not all been updated yet.
    onFoldersChanged: {
        Qt.callLater(pruneFolders);
        if (appGroupsInitialised)
            refreshAppGroups();
    }
    property string openFolderId: ""
    // What the next opening of a folder starts: "rename" selects its name,
    // "colour" shows the colour choices. A folder just made opens to rename.
    property string folderIntent: ""
    property string folderHoverId: ""
    property bool folderHoverReady: false
    property string folderDropId: ""
    property int folderDropIndex: -1
    property real dragPointerX: 0
    property real dragPointerY: 0
    property real dragRailX: 0
    property real dragRailY: 0
    property real dragLift: 0
    Behavior on dragLift  {
        NumberAnimation {
            duration: Theme.reducedMotion ? 0 : 115
            easing.type: Easing.OutCubic
        }
    }
    // Folder edits go through the pure model in DockFolders.js. Each one reads
    // the saved layout, applies one operation and saves the result, or changes
    // nothing when the model refuses it.
    readonly property var folderContext: ({
            "identityOf": id => root.pinIdentity(id)
        })
    function folderById(id) {
        return DockFolders.find(folders, id);
    }
    function memberGroup(id) {
        const existing = folderMemberGroups[pinIdentity(id)];
        if (existing)
            return existing;
        const entry = desktopEntryFor(normaliseAppId(id));
        return entry ? {
            "id": normaliseAppId(entry.startupClass || entry.id),
            "desktopEntry": entry,
            "windows": []
        } : null;
    }
    function memberPresentation(id) {
        const entry = memberGroup(id)?.desktopEntry;
        return DesktopLayout.presentation(preferences, "app:" + pinIdentity(id), "dock", entry?.name || id, entry?.icon || "application-x-executable", true, false);
    }
    function folderIcon(id) {
        return memberPresentation(id).icon;
    }
    function folderName(id) {
        return memberPresentation(id).label;
    }
    function folderAppState(id) {
        if (!id)
            return {
                "active": false,
                "running": false,
                "windows": 0
            };
        const group = memberGroup(id);
        const windows = group?.windows || [];
        let active = false;
        for (const window of windows)
            if (window?.activated || window === lastActiveWindow)
                active = true;
        return {
            "active": active,
            "running": windows.length > 0,
            "windows": windows.length
        };
    }
    function activeFolderApp(id) {
        const folder = folderById(id);
        if (!folder)
            return "";
        for (const app of folder.apps)
            if (folderAppState(app).active)
                return app;
        return "";
    }
    function savedLayout() {
        return {
            "pinned": pinnedApps.slice(),
            "order": appOrder.slice(),
            "folders": folders.map(folder => Object.assign({}, folder, {
                            "apps": folder.apps.slice()
                        }))
        };
    }
    // The one place the dock layout is written: the pinned apps, their order
    // and the folders. Without a saved `dock_apps` layout the pins live in the
    // dock's own state file, as a list of additions and a list of removals.
    function saveLayout(next) {
        const added = next.pinned.filter(id => pinnedApps.indexOf(id) < 0);
        const removed = pinnedApps.filter(id => next.pinned.indexOf(id) < 0);
        const changes = {};
        if (JSON.stringify(next.folders) !== JSON.stringify(folders))
            changes.dockFolders = next.folders;
        if (preferences.dockApps) {
            changes.dockApps = {
                "pinnedApps": next.pinned,
                "order": next.order
            };
        } else {
            const touched = value => added.indexOf(pinIdentity(value)) >= 0 || removed.indexOf(pinIdentity(value)) >= 0;
            dockState.pinnedApps = dockState.pinnedApps.filter(value => !touched(value)).concat(added);
            dockState.unpinnedApps = dockState.unpinnedApps.filter(value => !touched(value)).concat(removed);
            dockState.order = next.order;
        }
        if (Object.keys(changes).length > 0)
            BinguxPreferences.saveDesktop(changes);
        dockState.sync();
    }
    // Saves a folder edit and shows it now. `next` is null when the model
    // refused the edit.
    function applyFolderEdit(next) {
        if (!next)
            return false;
        saveLayout(next);
        refreshDebounce.stop();
        refreshAppGroupsNow();
        return true;
    }
    // Dissolves folders a file written by an older version can hold: empty
    // ones and ones with a single app.
    function pruneFolders() {
        if (!BinguxPreferences.loaded)
            return;
        const layout = savedLayout();
        const next = DockFolders.normalise(layout, folderContext);
        if (JSON.stringify(next) !== JSON.stringify(layout))
            applyFolderEdit(next);
    }
    function addToFolder(appId, folderId, destination) {
        const group = appGroups.find(item => item.id === appId);
        if (!group?.desktopEntry)
            return false;
        return applyFolderEdit(DockFolders.addTo(savedLayout(), folderContext, folderId, group.desktopEntry.id, destination));
    }
    function createFolder(sourceId, targetId) {
        const source = appGroups.find(group => group.id === sourceId);
        const target = appGroups.find(group => group.id === targetId);
        if (!source?.desktopEntry || !target?.desktopEntry)
            return false;
        const id = DockFolders.newId(folders, Date.now());
        const next = DockFolders.create(savedLayout(), folderContext, {
                "id": id,
                "name": DockFolders.DEFAULT_NAME,
                "color": Theme.gnomeAccentName,
                "source": source.desktopEntry.id,
                "target": target.desktopEntry.id,
                "visible": appGroups.filter(group => !group.exiting).map(group => group.folder ? group.id : pinIdentity(group.desktopEntry?.id || group.id))
            });
        if (!applyFolderEdit(next))
            return false;
        openFolderId = id;
        return true;
    }
    function removeFromFolder(folderId, appId, slot) {
        return applyFolderEdit(DockFolders.removeFrom(savedLayout(), folderContext, folderId, appId, slot));
    }
    function moveInFolder(folderId, appId, index) {
        return applyFolderEdit(DockFolders.reorder(savedLayout(), folderContext, folderId, appId, index));
    }
    function renameFolder(folderId, name) {
        return applyFolderEdit(DockFolders.rename(savedLayout(), folderId, name));
    }
    function recolourFolder(folderId, color) {
        return applyFolderEdit(DockFolders.recolour(savedLayout(), folderId, color));
    }
    function ungroupFolder(folderId) {
        if (openFolderId === folderId)
            openFolderId = "";
        return applyFolderEdit(DockFolders.ungroup(savedLayout(), folderContext, folderId));
    }
    property var installedSteamGames: []
    // A layer menu can temporarily clear the compositor's active toplevel.
    property var lastActiveWindow: ToplevelManager.activeToplevel
    property var windowFocusHistory: []
    property var minimisedWindowHistory: []
    property var groupRestoreTargets: ({})
    function rememberFocusedWindow() {
        const window = ToplevelManager.activeToplevel;
        if (window)
            windowFocusHistory = [window].concat(windowFocusHistory.filter(previous => previous && previous !== window));
    }
    Connections {
        target: ToplevelManager
        function onActiveToplevelChanged() {
            root.rememberFocusedWindow();
            if (ToplevelManager.activeToplevel)
                root.lastActiveWindow = ToplevelManager.activeToplevel;
        }
    }
    // Keep live groups stable while the compositor publishes transient
    // toplevels or changes the order of its foreign-toplevel list.
    property var observedGroupOrder: []
    property bool appGroupsInitialised: false
    property bool startupReady: false
    property string startupLayoutKey: ""
    // The dock slides up from below the screen edge once, when it first maps.
    property real enterOffset: startupReady ? 0 : (root.height + root.itemSize + 16) / 2
    Behavior on enterOffset  {
        NumberAnimation {
            duration: Theme.reducedMotion ? 0 : 360
            easing.type: Easing.OutCubic
        }
    }
    visible: startupReady
    onStartupReadyChanged: if (startupReady)
        Startup.dockMapped()
    Timer {
        id: startupSettle
        interval: 60
        onTriggered: if (BinguxPreferences.loaded)
            root.finishStartup()
    }
    Timer {
        id: startupDeadline
        interval: 1500
        onTriggered: root.finishStartup()
    }
    // Preferences are read synchronously, so they may be ready before this
    // connection exists.
    property QtObject initialPreferences: QtObject {
        Component.onCompleted: if (!root.startupReady && BinguxPreferences.loaded) {
            root.refreshAppGroups();
            startupSettle.restart();
        }
    }
    Connections {
        target: BinguxPreferences
        function onLoadedChanged() {
            if (!root.startupReady && BinguxPreferences.loaded) {
                root.refreshAppGroups();
                startupSettle.restart();
            }
        }
    }
    function finishStartup() {
        refreshDebounce.stop();
        root.refreshAppGroupsNow();
        startupSettle.stop();
        startupDeadline.stop();
        // Let the Repeater and RowLayout polish their final sizes before map.
        Qt.callLater(() => {
                root.startupReady = true;
                orderCache.restart();
            });
    }
    Timer {
        id: orderCache
        interval: 500
        onTriggered: {
            const order = root.appGroups.filter(group => !group.exiting).map(group => group.id);
            if (JSON.stringify(order) !== JSON.stringify(dockState.observedOrder)) {
                dockState.observedOrder = order;
                dockState.sync();
            }
        }
    }
    function updateDockSize() {
        const next = root.iconSizeForWidth(root.width, root.appGroups.length, root.pinnedGroupCount, root.preferredIconSize);
        if (root.effectiveIconSize !== next)
            root.effectiveIconSize = next;
    }
    onAppGroupsChanged: {
        Qt.callLater(root.updateDockSize);
        dockSizeSettle.restart();
        rectangleUpdate.restart();
    }
    onWidthChanged: {
        root.updateDockSize();
        dockSizeSettle.restart();
        rectangleUpdate.restart();
    }
    onPreferredIconSizeChanged: root.updateDockSize()
    onPinnedGroupCountChanged: root.updateDockSize()
    onHeightChanged: rectangleUpdate.restart()
    onVisibleChanged: {
        root.updateDockSize();
        dockSizeSettle.restart();
        rectangleUpdate.restart();
    }
    onDragOffsetChanged: rectangleUpdate.restart()
    onSettleOffsetChanged: rectangleUpdate.restart()
    Timer {
        id: rectangleUpdate
        interval: 16
        onTriggered: {
            for (let i = 0; i < dockItems.count; i++) {
                const item = dockItems.itemAt(i);
                if (item)
                    item.publishRectangle();
            }
            root.updateTooltipPosition();
            root.updateFolderAnchor();
        }
    }
    Timer {
        id: dockSizeSettle
        interval: 100
        onTriggered: root.updateDockSize()
    }
    Instantiator {
        model: ToplevelManager.toplevels
        delegate: Connections {
            required property var modelData
            target: modelData
            // The initial app ID can arrive before this Connections object exists.
            Component.onCompleted: root.associatePendingLaunchToplevel(modelData)
            function onAppIdChanged() {
                root.associatePendingLaunchToplevel(modelData);
                root.refreshAppGroups();
            }
            function onParentChanged() {
                root.refreshAppGroups();
            }
            // Titles can identify Steam games whose engine exposes a different
            // app ID from the Steam desktop entry.
            function onTitleChanged() {
                const appId = root.normaliseAppId(modelData.appId || "");
                const desktopEntry = appId ? DesktopEntries.byId(appId) || DesktopEntries.byId(appId + ".desktop") || DesktopEntries.heuristicLookup(appId) : null;
                const steamMatch = SteamApplications.entryForWindow(DesktopEntries.applications.values, appId, modelData.title, desktopEntry) || SteamApplications.gameForWindow(root.installedSteamGames, appId, modelData.title, desktopEntry);
                if (!appId || steamMatch || (!desktopEntry && !root.steamDesktopEntryCache.has(appId)))
                    root.refreshAppGroups();
            }
            function onScreensChanged() {
                root.refreshAppGroups();
            }
            function onMinimizedChanged() {
                const remaining = root.minimisedWindowHistory.filter(window => window && window !== modelData);
                root.minimisedWindowHistory = modelData.minimized ? [modelData].concat(remaining) : remaining;
                root.refreshAppGroups();
            }
        }
    }
    property string draggedId: ""
    property real dragOffset: 0
    // Where a release would put the dragged tile: the slot nearest the pointer.
    property int dropIndex: -1
    // The slot the other tiles have made room at. It follows dropIndex after a
    // short pause, so a tile does not slide away from under a pointer that is
    // still on its way to the middle of it to make a folder.
    property int previewIndex: -1
    readonly property bool dropPinned: dropIndex >= 0 && dropIndex < appGroups.length && isPinned(appGroups[dropIndex])
    readonly property bool previewPinned: previewIndex >= 0 && previewIndex < appGroups.length && isPinned(appGroups[previewIndex])
    readonly property int previewPinnedCount: {
        const source = groupIndex(draggedId);
        return source < 0 || previewIndex < 0 ? pinnedGroupCount : pinnedGroupCount + Number(previewPinned) - Number(isPinned(appGroups[source]));
    }
    Timer {
        id: previewDelay
        interval: 160
        onTriggered: root.previewIndex = root.dropIndex
    }
    // Called whenever the pointer moves during a drag.
    function syncPreview() {
        if (previewIndex < 0 || Theme.reducedMotion) {
            previewIndex = dropIndex;
            previewDelay.stop();
        } else if (dropIndex === previewIndex || folderHoverId.length > 0) {
            previewDelay.stop();
        } else if (!previewDelay.running) {
            previewDelay.restart();
        }
    }
    property bool settlingDrag: false
    property bool committingReorder: false
    property string settlingId: ""
    property int settlingTarget: -1
    property real settleOffset: 0
    property var tooltipOwner: null
    readonly property real dockTopFromBottom: height - dockSurface.y + margins.bottom

    Timer {
        id: refreshDebounce
        // Coalesce compositor notifications into one frame without making a
        // newly opened window feel delayed.
        interval: 16
        onTriggered: root.refreshAppGroupsNow()
    }

    Process {
        id: steamGameCatalog
        command: [Python.python, Python.helper("steam-games.py")]
        running: Startup.settled
        stdout: StdioCollector {
            onStreamFinished: {
                try {
                    root.installedSteamGames = JSON.parse(text);
                    root.steamDesktopEntryCache = new Map();
                    root.refreshAppGroups();
                } catch (error) {
                    console.warn("Could not read installed Steam games:", error);
                }
            }
        }
        stderr: StdioCollector {
            onStreamFinished: if (text.trim())
                console.warn("Steam game discovery:", text.trim())
        }
    }
    Timer {
        interval: 300000
        running: true
        repeat: true
        onTriggered: if (!steamGameCatalog.running)
            steamGameCatalog.running = true
    }

    Timer {
        id: tooltipHideDelay
        interval: 120
        onTriggered: {
            if (root.tooltipOwner === null)
                dockTooltip.shown = false;
        }
    }

    DockTooltip {
        id: dockTooltip
        screen: root.screen
        anchorBottom: root.dockTopFromBottom
    }
    DockWindowActions {
        id: windowBridge
    }
    // Compiles a surface on first use and keeps it, so rarely used surfaces
    // stay out of start-up.
    function loadLazily(loader, file, properties) {
        if (!loader.item) {
            loader.setSource(Qt.resolvedUrl(file), properties);
            loader.active = true;
            if (!loader.item)
                console.warn(file + " failed to load:", loader.source.toString());
        }
        return loader.item;
    }
    Loader {
        id: windowMenuLoader
        active: false
        asynchronous: false
    }
    readonly property var windowMenu: windowMenuLoader.item
    function ensureWindowMenu() {
        return loadLazily(windowMenuLoader, "DockWindowMenu.qml", {
                "objectName": "dockWindowMenu",
                "bridge": windowBridge,
                "screen": Qt.binding(() => root.screen)
            });
    }
    // point is in screen coordinates: the window menu's popup is screen-sized.
    function openWindowActions(toplevel, x, y) {
        if (!ensureWindowMenu())
            return;
        closeMenus();
        windowMenu.openFor(toplevel, x, y, "");
    }
    Loader {
        id: folderMenuLoader
        active: false
        asynchronous: false
    }
    function openFolderMenu(id, x, y) {
        const menu = loadLazily(folderMenuLoader, "DockFolderMenu.qml", {
                "objectName": "dockFolderMenu",
                "dock": root,
                "screen": Qt.binding(() => root.screen)
            });
        if (!menu)
            return;
        closeMenus();
        menu.openFor(id, x, y);
    }
    Loader {
        id: folderPopupLoader
        active: false
        asynchronous: false
    }
    function ensureFolderPopup() {
        return loadLazily(folderPopupLoader, "DockFolderPopup.qml", {
                "objectName": "dockFolderPopup",
                "dock": root,
                "folderId": Qt.binding(() => root.openFolderId),
                "screen": Qt.binding(() => root.screen),
                "anchorBottom": Qt.binding(() => root.dockTopFromBottom)
            });
    }
    PanelWindow {
        id: folderDragOverlay
        screen: root.screen
        visible: root.draggedId.length > 0 && !!root.appGroups.find(group => group.id === root.draggedId)?.desktopEntry
        color: "transparent"
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.namespace: "bingux-dock-folder-drag"
        WlrLayershell.keyboardFocus: WlrKeyboardFocus.None
        anchors {
            top: true
            bottom: true
            left: true
            right: true
        }
        mask: Region {
        }
        OsIconImage {
            x: root.dragRailX + (root.dragPointerX - root.dragRailX) * root.dragLift - width / 2
            y: root.dragRailY + (root.dragPointerY - root.dragRailY) * root.dragLift - height / 2
            width: root.iconSize
            height: root.iconSize
            implicitSize: root.iconSize
            source: root.draggedId ? root.folderIcon(root.draggedId) : "application-x-executable"
            scale: 1.08
            opacity: root.dragLift * (folderPopup?.visible ? 0 : 1)
        }
    }
    function folderTile(id) {
        for (let index = 0; index < dockItems.count; index++) {
            const button = dockItems.itemAt(index);
            if (button?.currentGroup.id === id)
                return button;
        }
        return null;
    }
    // Keeps the open folder's card over its tile while the dock reflows
    // (a folder made or emptied changes the dock's width).
    function updateFolderAnchor() {
        const button = folderPopup?.visible ? folderTile(openFolderId) : null;
        if (!button)
            return;
        folderPopup.anchorX = screenPoint(button, button.width / 2, 0).x;
        folderPopup.previewIcon = button.folderPreview;
        const origin = screenPoint(button.folderPreview, 0, 0);
        folderPopup.originX = origin.x;
        folderPopup.originY = origin.y;
    }
    function openFolder(id, intent) {
        if (!folderById(id) || !ensureFolderPopup())
            return;
        closeMenus();
        const wasOpen = folderPopup.visible;
        const same = openFolderId === id;
        openFolderId = id;
        const button = folderTile(id);
        if (button) {
            folderPopup.anchorX = screenPoint(button, button.width / 2, 0).x;
            folderPopup.previewIcon = button.folderPreview;
            const origin = screenPoint(button.folderPreview, 0, 0);
            folderPopup.originX = origin.x;
            folderPopup.originY = origin.y;
        }
        folderIntent = intent || "";
        if (!wasOpen)
            folderPopup.visible = true;
        else if (same)
            folderPopup.applyIntent();
    }

    PanelWindow {
        id: launchOverlay
        screen: root.screen
        visible: false
        color: "transparent"
        implicitHeight: root.iconSize * 4 + Theme.padding * 2
        anchors {
            bottom: true
            left: true
            right: true
        }
        margins.left: root.margins.left
        margins.right: root.margins.right
        margins.bottom: root.margins.bottom
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.namespace: "gnoblin-dock-launch"
        WlrLayershell.keyboardFocus: WlrKeyboardFocus.None
        mask: Region {
        }

        function play(icon) {
            if (Theme.reducedMotion)
                return;
            const position = icon.mapToItem(root.contentItem, 0, 0);
            launchOrigin.x = position.x;
            launchOrigin.y = implicitHeight - root.height + position.y;
            launchOrigin.width = icon.width;
            launchOrigin.height = icon.height;
            const source = icon.source;
            visible = true;
            Qt.callLater(() => dockLaunchEffect.play(launchOrigin, source, false));
        }

        Item {
            id: launchOrigin
        }
        SearchLaunchEffect {
            id: dockLaunchEffect
            scaleOrigin: Item.Bottom
            onFinished: launchOverlay.visible = false
        }
    }

    function tooltipEntered(owner) {
        tooltipHideDelay.stop();
    }

    function showTooltip(owner) {
        if (!owner || owner.menuOpen || root.draggedId.length > 0)
            return;
        root.tooltipOwner = owner;
        dockTooltip.text = owner.tooltipText;
        root.updateTooltipPosition();
        dockTooltip.shown = true;
    }

    function updateTooltipPosition() {
        const owner = root.tooltipOwner;
        if (owner)
            dockTooltip.centreX = root.margins.left + owner.mapToItem(root.contentItem, owner.width / 2, 0).x;
    }

    function leaveTooltip(owner) {
        if (root.tooltipOwner !== owner)
            return;
        root.tooltipOwner = null;
        tooltipHideDelay.restart();
    }

    function dismissTooltip() {
        tooltipHideDelay.stop();
        root.tooltipOwner = null;
        dockTooltip.shown = false;
    }

    function closeMenus() {
        dismissTooltip();
        for (let index = 0; index < dockItems.count; ++index) {
            const item = dockItems.itemAt(index);
            if (item)
                item.menuOpen = false;
        }
    }

    function snapshotLayout() {
        return {
            "pinnedApps": pinnedApps.slice(),
            "order": appOrder.slice(),
            "applications": appGroups.filter(group => isPinned(group)).map(group => ({
                            "id": group.id,
                            "desktopId": group.desktopEntry ? group.desktopEntry.id : group.id
                        }))
        };
    }

    Settings {
        id: dockState
        location: "file://" + (Quickshell.env("XDG_CONFIG_HOME") || Quickshell.env("HOME") + "/.config") + "/gnoblin/dock.ini"
        category: "dock"
        property var order: []
        property var pinnedApps: []
        property var unpinnedApps: []
        property var observedOrder: []
    }
    function pinIdentity(appId) {
        if (DockFolders.isFolderId(appId))
            return appId;
        const entry = desktopEntryFor(normaliseAppId(appId));
        return normaliseAppId(entry ? entry.id : appId);
    }
    readonly property var pinnedApps: {
        if (preferences.dockApps)
            return preferences.dockApps.pinnedApps;
        const removed = dockState.unpinnedApps.map(id => pinIdentity(id));
        return [...new Set(settings.pinnedApps.concat(dockState.pinnedApps).map(id => pinIdentity(id)))].filter(id => id.length > 0 && removed.indexOf(id) < 0);
    }
    readonly property var appOrder: preferences.dockApps ? preferences.dockApps.order : dockState.order
    onAppOrderChanged: if (appGroupsInitialised)
        refreshAppGroups()
    onPinnedAppsChanged: if (appGroupsInitialised)
        refreshAppGroups()
    function isPinned(group) {
        if (DockFolders.isFolderId(group.id))
            return true;
        return pinnedApps.indexOf(pinIdentity(group.desktopEntry ? group.desktopEntry.id : group.id)) >= 0;
    }
    readonly property int pinnedGroupCount: appGroups.filter(group => isPinned(group)).length
    function sectionDestination(id, destination) {
        const source = groupIndex(id);
        if (source < 0)
            return -1;
        const pinned = isPinned(appGroups[source]);
        const first = pinned ? 0 : pinnedGroupCount;
        const last = pinned ? pinnedGroupCount - 1 : appGroups.length - 1;
        return Math.max(first, Math.min(last, destination));
    }
    // The layout with `group` pinned or unpinned; null when nothing changes.
    function layoutWithPin(group, pinned) {
        if (pinned && !group.desktopEntry)
            return null;
        const id = pinIdentity(group.desktopEntry ? group.desktopEntry.id : group.id);
        if (!id)
            return null;
        const layout = savedLayout();
        layout.pinned = layout.pinned.filter(value => pinIdentity(value) !== id);
        if (pinned)
            layout.pinned.push(id);
        return layout;
    }
    function setPinned(group, pinned) {
        const layout = layoutWithPin(group, pinned);
        if (layout)
            saveLayout(layout);
        refreshAppGroups();
    }

    function moveGroup(id, destination, pinned) {
        const ids = appGroups.map(group => group.id);
        const source = ids.indexOf(id);
        if (source < 0 || destination < 0 || destination >= ids.length)
            return;
        let layout = savedLayout();
        if (typeof pinned === "boolean") {
            if (pinned !== isPinned(appGroups[source]))
                layout = layoutWithPin(appGroups[source], pinned) || layout;
        } else {
            destination = sectionDestination(id, destination);
            if (source === destination)
                return;
        }
        ids.splice(source, 1);
        ids.splice(destination, 0, id);
        root.openOrder = ids.slice();
        layout.order = ids.concat(appOrder.filter(old => ids.indexOf(old) < 0));
        saveLayout(layout);
        refreshDebounce.stop();
        refreshAppGroupsNow();
    }

    function groupIndex(id) {
        for (let index = 0; index < root.appGroups.length; index++) {
            if (root.appGroups[index].id === id)
                return index;
        }
        return -1;
    }

    function slotPosition(index, pinnedCount) {
        const gap = pinnedCount > 0 && pinnedCount < appGroups.length && index >= pinnedCount ? Theme.padding : 0;
        return index * (root.itemSize + Theme.spaceSmall) + gap;
    }

    function dragDestination(id, offset) {
        const source = groupIndex(id);
        if (source < 0)
            return -1;
        const position = slotPosition(source, pinnedGroupCount) + offset;
        let destination = source, distance = Infinity;
        for (let index = 0; index < appGroups.length; index++) {
            const candidate = Math.abs(position - slotPosition(index, pinnedGroupCount));
            if (candidate < distance) {
                distance = candidate;
                destination = index;
            }
        }
        // An app without a launcher cannot become a persistent pin.
        return appGroups[source].desktopEntry ? destination : sectionDestination(id, destination);
    }

    // A point of `item` in screen coordinates, the space the popups use.
    function screenPoint(item, x, y) {
        const point = item.mapToItem(root.contentItem, x, y);
        return Qt.point(root.margins.left + point.x, (screen ? screen.height : 0) - root.height - root.margins.bottom + point.y);
    }

    function updateFolderDrag(sourceItem, mouse) {
        const point = sourceItem.mapToItem(root.contentItem, mouse.x, mouse.y);
        const pointer = screenPoint(sourceItem, mouse.x, mouse.y);
        dragPointerX = pointer.x;
        dragPointerY = pointer.y;
        for (let index = 0; index < dockItems.count; index++) {
            const source = dockItems.itemAt(index);
            if (source?.currentGroup.id !== draggedId)
                continue;
            const rail = screenPoint(source, source.width / 2, source.height / 2);
            dragRailX = rail.x;
            dragRailY = rail.y;
            dragLift = Math.max(0, Math.min(1, (Math.abs(dragPointerY - dragRailY) - 18) / 34));
            break;
        }
        let candidate = "";
        // Only an application can be dropped onto another tile: a folder
        // cannot go into a folder, and two folders do not merge.
        const draggable = !!appGroups.find(group => group.id === draggedId)?.desktopEntry;
        for (let index = 0; draggable && index < dockItems.count; index++) {
            const button = dockItems.itemAt(index);
            if (!button || button.currentGroup.id === draggedId || button.exiting)
                continue;
            // The tile's own place: not where a reorder preview has moved it.
            const centre = button.parent.mapToItem(root.contentItem, button.x + button.width / 2, button.y + button.height / 2);
            if (!button.currentGroup.folder && !button.currentGroup.desktopEntry)
                continue;
            if (Math.abs(point.x - centre.x) < root.iconSize * 0.5 && Math.abs(point.y - centre.y) < root.iconSize * 0.65) {
                candidate = button.currentGroup.id;
                break;
            }
        }
        if (candidate !== folderHoverId) {
            folderHoverId = candidate;
            folderHoverReady = false;
            folderHoverDelay.stop();
            if (candidate)
                folderHoverDelay.restart();
        }
        syncPreview();
        folderDropId = "";
        folderDropIndex = -1;
        const folder = folderById(openFolderId);
        if (!folder || !folderPopup || !folderPopup.visible)
            return;
        const left = folderPopup.panelX;
        const top = folderPopup.panelY;
        if (dragPointerX >= left && dragPointerX <= left + folderPopup.popupWidth && dragPointerY >= top && dragPointerY <= top + folderPopup.popupHeight) {
            folderDropId = folder.id;
            folderDropIndex = folderPopup.dropIndexAt(dragPointerX - left, dragPointerY - top);
            folderPopup.dragPageAt(dragPointerX - left);
        } else if (Math.abs(dragPointerX - folderPopup.anchorX) < root.iconSize * 0.8 && dragPointerY > top + folderPopup.popupHeight && dragPointerY < folderPopup.originY + root.iconSize / 2) {
            // Bridge the short gap between the dock tile and its popup.
            folderDropId = folder.id;
            folderDropIndex = folder.apps.length;
            folderPopup.stopDragPaging();
        } else {
            folderPopup.stopDragPaging();
        }
    }
    // A tile of the dock row under a point in screen coordinates, or null.
    function tileAt(x, y) {
        if (y < screenPoint(dockSurface, 0, 0).y)
            return null;
        for (let index = 0; index < dockItems.count; index++) {
            const button = dockItems.itemAt(index);
            if (!button || button.exiting)
                continue;
            const left = screenPoint(button, 0, 0).x;
            if (x >= left && x < left + button.width)
                return button;
        }
        return null;
    }
    // Where, in the saved order, an app dropped at screen x goes: before the
    // first pinned tile whose centre is to the right. Undefined: no such place.
    function orderSlotAt(x) {
        for (let index = 0; index < dockItems.count; index++) {
            const button = dockItems.itemAt(index);
            if (!button || button.exiting || !isPinned(button.currentGroup) || x >= screenPoint(button, button.width / 2, 0).x)
                continue;
            const group = button.currentGroup;
            const identity = pinIdentity(group.folder ? group.id : group.desktopEntry?.id || group.id);
            const slot = appOrder.findIndex(entry => pinIdentity(entry) === identity);
            if (slot >= 0)
                return slot;
        }
        return pinnedGroupCount > 0 ? appOrder.length : undefined;
    }
    // An app of an open folder is dragged out of its card. The folder tile
    // under the pointer lights up as a drop target. Pass -1 to clear it.
    property string memberDropId: ""
    function updateMemberDrag(x, y) {
        const tile = x < 0 ? null : tileAt(x, y);
        memberDropId = tile && tile.currentGroup.folder && tile.currentGroup.id !== openFolderId ? tile.currentGroup.id : "";
    }
    // Dropped outside the card: onto a folder tile it joins that folder, on the
    // dock row it takes that place, anywhere else it goes just after its folder.
    function finishMemberDrag(folderId, appId, x, y) {
        const target = memberDropId;
        memberDropId = "";
        if (target)
            return applyFolderEdit(DockFolders.addTo(savedLayout(), folderContext, target, appId));
        const overDock = y >= screenPoint(dockSurface, 0, 0).y;
        return removeFromFolder(folderId, appId, overDock ? orderSlotAt(x) : undefined);
    }
    Timer {
        id: folderHoverDelay
        interval: 420
        onTriggered: {
            const target = root.folderHoverId;
            root.folderHoverReady = true;
            if (root.folderById(target)) {
                root.openFolder(target);
                if (folderPopup)
                    folderPopup.page = 0;
            }
        }
    }

    function liveReorderShift(index, id) {
        const movingIndex = root.groupIndex(root.draggedId);
        if (movingIndex < 0 || root.previewIndex < 0 || id === root.draggedId)
            return 0;
        let destination = index;
        if (movingIndex < root.previewIndex && index > movingIndex && index <= root.previewIndex)
            destination--;
        if (movingIndex > root.previewIndex && index >= root.previewIndex && index < movingIndex)
            destination++;
        return slotPosition(destination, previewPinnedCount) - slotPosition(index, pinnedGroupCount);
    }
    property var emptyAppIdGroupAssociations: []
    property var launchAttempts: ({})
    property var launchFailures: ({})
    property int launchSequence: 0
    readonly property int launchFailureTimeout: 5 * 60 * 1000

    function clearLaunchFailure(id) {
        const failures = Object.assign({}, launchFailures);
        delete failures[id];
        launchFailures = failures;
    }

    function failLaunch(id, serial, message) {
        const attempt = launchAttempts[id];
        if (!attempt || attempt.serial !== serial)
            return;
        const group = appGroups.find(item => item.id === id);
        if (group && group.windows.some(window => !attempt.windows.includes(window)))
            return;
        launchFailures = Object.assign({}, launchFailures, {
                [id]: {
                    "message": message,
                    "windows": attempt.windows,
                    "expiresAt": Date.now() + root.launchFailureTimeout
                }
            });
        const attempts = Object.assign({}, launchAttempts);
        delete attempts[id];
        launchAttempts = attempts;
        if (pendingLaunchGroupId === id)
            pendingLaunchGroupId = "";
        ShellNotifications.send("Could not open " + (group?.desktopEntry?.name || attempt.name || id), message, {
                "retryDesktopId": id
            });
    }

    function animateLaunchFor(groupId) {
        for (let index = 0; index < dockItems.count; index++) {
            const button = dockItems.itemAt(index);
            if (button && button.currentGroup.id === groupId) {
                button.animateLaunch();
                return;
            }
        }
    }

    // External launchers (search, notifications and calendar) dispatch the
    // application themselves. Share the same dock loading state so every
    // launch source presents the same pill while its window is appearing.
    function beginExternalLaunch(appId, name) {
        const entry = desktopEntryFor(normaliseAppId(appId));
        if (!entry)
            return false;
        const group = appGroups.find(item => item.desktopEntry && item.desktopEntry.id === entry.id);
        const groupId = group ? group.id : normaliseAppId(entry.startupClass || entry.id);
        const windows = group ? (group.windows || []).slice() : [];
        clearLaunchFailure(groupId);
        const serial = ++root.launchSequence;
        root.launchAttempts = Object.assign({}, root.launchAttempts, {
                [groupId]: {
                    "serial": serial,
                    "name": name || entry.name || groupId,
                    "windows": windows,
                    "deadline": Date.now() + Theme.launchTimeout,
                    "reportFailure": false
                }
            });
        // The initiating surface owns the growing icon animation.
        return true;
    }

    function endExternalLaunch(appId) {
        const entry = desktopEntryFor(normaliseAppId(appId));
        if (!entry)
            return;
        const group = appGroups.find(item => item.desktopEntry && item.desktopEntry.id === entry.id);
        const groupId = group ? group.id : normaliseAppId(entry.startupClass || entry.id);
        const attempt = launchAttempts[groupId];
        if (!attempt || attempt.reportFailure !== false)
            return;
        const attempts = Object.assign({}, launchAttempts);
        delete attempts[groupId];
        launchAttempts = attempts;
    }

    function cancelLaunch(groupId) {
        if (!groupId || !launchAttempts[groupId])
            return false;
        const attempts = Object.assign({}, launchAttempts);
        delete attempts[groupId];
        launchAttempts = attempts;
        if (pendingLaunchGroupId === groupId) {
            pendingLaunchTimer.stop();
            if (pendingLaunchToplevel) {
                removeToplevelAssociation(pendingLaunchToplevel);
                pendingLaunchToplevel = null;
            }
            pendingLaunchGroupId = "";
        }
        return true;
    }

    Timer {
        interval: 250
        running: Object.keys(root.launchAttempts).length > 0 || Object.keys(root.launchFailures).length > 0
        repeat: true
        onTriggered: {
            const attempts = Object.assign({}, root.launchAttempts);
            for (const id of Object.keys(attempts)) {
                const attempt = attempts[id];
                const group = root.appGroups.find(item => item.id === id);
                if (group && group.windows.some(window => !attempt.windows.includes(window))) {
                    delete attempts[id];
                    root.clearLaunchFailure(id);
                }
            }
            root.launchAttempts = attempts;
            for (const id of Object.keys(attempts)) {
                if (Date.now() < attempts[id].deadline)
                    continue;
                if (attempts[id].reportFailure === false) {
                    const pending = Object.assign({}, root.launchAttempts);
                    delete pending[id];
                    root.launchAttempts = pending;
                } else {
                    root.failLaunch(id, attempts[id].serial, "No new application window appeared. The app may still be starting or running in the background.");
                }
            }
            for (const id of Object.keys(root.launchFailures)) {
                const failure = root.launchFailures[id];
                if (failure.expiresAt && Date.now() >= failure.expiresAt) {
                    root.clearLaunchFailure(id);
                    continue;
                }
                const group = root.appGroups.find(item => item.id === id);
                if (group && group.windows.some(window => !failure.windows.includes(window)))
                    root.clearLaunchFailure(id);
            }
        }
    }

    property string pendingLaunchGroupId: ""
    property string launchFeedbackToken: ""
    onPendingLaunchGroupIdChanged: {
        if (pendingLaunchGroupId === "") {
            LaunchFeedback.end(launchFeedbackToken);
            launchFeedbackToken = "";
        }
    }
    Component.onDestruction: LaunchFeedback.end(launchFeedbackToken)
    property var pendingLaunchToplevel: null

    function normaliseAppId(appId) {
        if (!appId || appId.length === 0)
            return "";
        return appId.endsWith(".desktop") ? appId.slice(0, -8) : appId;
    }

    property var desktopEntryCache: new Map()
    function desktopEntryFor(appId) {
        if (!appId)
            return null;
        const cache = desktopEntryCache;
        if (cache.has(appId))
            return cache.get(appId);
        const entry = DesktopEntries.byId(appId) || DesktopEntries.byId(appId + ".desktop") || DesktopEntries.heuristicLookup(appId) || null;
        cache.set(appId, entry);
        return entry;
    }
    property var steamDesktopEntryCache: new Map()
    function steamGameEntry(game) {
        const appId = String(game.appId);
        return {
            "id": "steam_app_" + appId,
            "startupClass": "",
            "name": game.name,
            "icon": game.iconPath || "application-x-executable",
            "steamAppId": appId,
            "actions": [],
            "execString": "steam steam://rungameid/" + appId,
            "command": ["steam", "steam://rungameid/" + appId],
            "workingDirectory": ""
        };
    }
    function desktopEntryForWindow(appId, title) {
        const id = root.normaliseAppId(appId || "");
        const exactEntry = id ? DesktopEntries.byId(id) || DesktopEntries.byId(id + ".desktop") || DesktopEntries.heuristicLookup(id) : null;
        const cache = root.steamDesktopEntryCache;
        if (exactEntry && !SteamApplications.steamAppId(exactEntry))
            return exactEntry;
        if (id && cache.has(id))
            return cache.get(id);
        const steamEntries = DesktopEntries.applications.values;
        const steamShortcut = SteamApplications.entryForWindow(steamEntries, id, title, exactEntry);
        const steamGame = SteamApplications.gameForWindow(root.installedSteamGames, id, title, exactEntry);
        let steamEntry = steamShortcut;
        if (steamShortcut && steamGame && steamGame.iconPath)
            steamEntry = SteamApplications.wrappedDesktopEntry(steamShortcut, steamGame);
        else if (!steamEntry && steamGame)
            steamEntry = root.steamGameEntry(steamGame);
        if (steamEntry) {
            if (id) {
                const updatedCache = new Map(cache);
                updatedCache.set(id, steamEntry);
                root.steamDesktopEntryCache = updatedCache;
            }
            return steamEntry;
        }
        if (exactEntry)
            return exactEntry;
        return id ? DesktopEntries.heuristicLookup(id) || null : null;
    }
    function menuLabel(value, fallback) {
        const text = typeof value === "string" && value.length > 0 ? value : fallback;
        return text.slice(0, 256);
    }

    function associatedGroupIdFor(toplevel) {
        const associations = root.emptyAppIdGroupAssociations;
        for (let index = 0; index < associations.length; index++) {
            const association = associations[index];
            if (association.toplevel === toplevel)
                return association.groupId;
        }
        return "";
    }

    function toplevelGroupId(toplevel) {
        const appId = toplevel && typeof toplevel.appId === "string" ? toplevel.appId : "";
        const normalisedAppId = root.normaliseAppId(appId);
        const desktopEntry = root.desktopEntryForWindow(normalisedAppId, toplevel.title);
        const desktopEntryIdentity = desktopEntry ? root.normaliseAppId(desktopEntry.startupClass || desktopEntry.id) : "";
        return desktopEntryIdentity.length > 0 ? desktopEntryIdentity : normalisedAppId;
    }

    function associatePendingLaunchToplevel(toplevel) {
        const toplevelGroupId = root.toplevelGroupId(toplevel);
        if (!toplevel || root.pendingLaunchGroupId.length === 0)
            return;
        if (toplevelGroupId.length > 0) {
            if (toplevelGroupId !== root.pendingLaunchGroupId)
                return;
            if (root.pendingLaunchToplevel) {
                root.removeToplevelAssociation(root.pendingLaunchToplevel);
                root.pendingLaunchToplevel = null;
            }
            root.pendingLaunchGroupId = "";
            pendingLaunchTimer.stop();
            return;
        }
        if (root.pendingLaunchToplevel || root.associatedGroupIdFor(toplevel).length > 0)
            return;
        const groupId = root.pendingLaunchGroupId;
        const associations = root.emptyAppIdGroupAssociations.slice();
        associations.push({
                "toplevel": toplevel,
                "groupId": groupId
            });
        root.emptyAppIdGroupAssociations = associations;
        root.pendingLaunchToplevel = toplevel;
    }

    function removeToplevelAssociation(toplevel) {
        const associations = [];
        const currentAssociations = root.emptyAppIdGroupAssociations;
        for (let index = 0; index < currentAssociations.length; index++) {
            if (currentAssociations[index].toplevel !== toplevel)
                associations.push(currentAssociations[index]);
        }
        root.emptyAppIdGroupAssociations = associations;
    }

    function refreshAppGroups() {
        // start() leaves an already pending frame in place. A busy window
        // must not postpone all dock updates by repeatedly restarting it.
        refreshDebounce.start();
    }

    property var openOrder: []
    property var groupNewestSerial: ({})
    // Each window gets a serial the first time the dock sees it. Serials only
    // grow, so they give a stable identity to windows that carry no app ID
    // (a list index is reused as windows close) and a creation order for the
    // dock: a group sits where its newest window opened.
    property var windowSerials: new Map()
    property int nextWindowSerial: 1
    function windowSerial(toplevel) {
        let serial = windowSerials.get(toplevel);
        if (serial === undefined) {
            serial = nextWindowSerial++;
            windowSerials.set(toplevel, serial);
        }
        return serial;
    }
    function forgetClosedWindows(toplevels) {
        const live = new Set(toplevels);
        for (const known of Array.from(windowSerials.keys())) {
            if (!live.has(known))
                windowSerials.delete(known);
        }
    }
    function newestWindowSerial(group) {
        let newest = 0;
        for (const window of group.windows)
            newest = Math.max(newest, window ? windowSerial(window) : 0);
        return newest;
    }

    function refreshAppGroupsNow() {
        const previousGroups = root.appGroups;
        const previousIds = {};
        const previousGroupsById = {};
        for (const previousGroup of previousGroups) {
            previousIds[previousGroup.id] = true;
            previousGroupsById[previousGroup.id] = previousGroup;
        }
        const observedOrder = root.observedGroupOrder.length > 0 ? root.observedGroupOrder.slice() : previousGroups.map(group => group.id);
        const groups = [];
        const groupIndexes = {};
        const discoveryIndexes = {};
        const addGroup = function addGroup(appId, fallbackId, title) {
            const normalisedAppId = root.normaliseAppId(appId);
            if (normalisedAppId.length === 0 && fallbackId.length === 0)
                return -1;
            const desktopEntry = root.desktopEntryForWindow(normalisedAppId, title);
            const desktopEntryIdentity = desktopEntry ? root.normaliseAppId(desktopEntry.startupClass || desktopEntry.id) : "";
            const groupId = desktopEntryIdentity.length > 0 ? desktopEntryIdentity : normalisedAppId.length > 0 ? normalisedAppId : fallbackId;
            if (groupIndexes[groupId] !== undefined) {
                const existingGroup = groups[groupIndexes[groupId]];
                if (!existingGroup.desktopEntry && desktopEntry)
                    existingGroup.desktopEntry = desktopEntry;
                return groupIndexes[groupId];
            }

            // A window with no desktop entry has no catalogue name. Say what
            // the window is: its app ID, or its title when it has none.
            const group = {
                "id": groupId,
                "desktopEntry": desktopEntry,
                "displayName": normalisedAppId.length > 0 ? normalisedAppId : title && title.length > 0 ? title : "Window",
                "windows": [],
                "entering": false,
                "exiting": false
            };
            groupIndexes[groupId] = groups.length;
            discoveryIndexes[groupId] = groups.length;
            groups.push(group);
            return groupIndexes[groupId];
        };
        const toplevels = ToplevelManager.toplevels.values;
        // Resolve any game identity before grouping so an earlier window for
        // the same app ID also receives a later window's exact Steam match.
        for (let index = 0; index < toplevels.length; index++) {
            const toplevel = toplevels[index];
            if (toplevel)
                root.desktopEntryForWindow(toplevel.appId, toplevel.title);
        }
        for (let index = 0; index < root.pinnedApps.length; index++) {
            addGroup(root.pinnedApps[index], "");
        }
        for (let index = 0; index < toplevels.length; index++) {
            const toplevel = toplevels[index];
            if (!toplevel)
                continue;
            const hasAppId = typeof toplevel.appId === "string" && toplevel.appId.length > 0;
            const associatedGroupId = root.associatedGroupIdFor(toplevel);
            const title = typeof toplevel.title === "string" ? toplevel.title.trim() : "";
            // Gnoblin does not emit optional foreign-toplevel output events.
            // An empty screens list says nothing about window visibility.
            if (toplevel.parent || (!hasAppId && title.length === 0 && associatedGroupId.length === 0))
                continue;
            const fallbackId = !hasAppId && associatedGroupId.length > 0 ? associatedGroupId : "window-" + root.windowSerial(toplevel);
            const groupIndex = addGroup(toplevel.appId, fallbackId, title);
            if (groupIndex >= 0)
                groups[groupIndex].windows.push(toplevel);
        }
        root.forgetClosedWindows(toplevels);
        const memberGroups = {};
        const memberIds = new Set();
        for (const folder of root.folders) {
            for (const appId of folder.apps || []) {
                const identity = root.pinIdentity(appId);
                memberIds.add(identity);
                const group = groups.find(item => root.pinIdentity(item.desktopEntry?.id || item.id) === identity);
                if (group)
                    memberGroups[identity] = group;
            }
        }
        root.folderMemberGroups = memberGroups;
        for (const folder of root.folders) {
            const windows = [];
            for (const id of folder.apps || [])
                windows.push(...(memberGroups[root.pinIdentity(id)]?.windows || []));
            groups.push({
                    "id": folder.id,
                    "desktopEntry": null,
                    "windows": windows,
                    "entering": false,
                    "exiting": false,
                    "folder": true
                });
            discoveryIndexes[folder.id] = groups.length - 1;
            groupIndexes[folder.id] = groups.length - 1;
        }
        const visibleGroups = groups.filter(group => group.folder || !memberIds.has(root.pinIdentity(group.desktopEntry?.id || group.id)));
        const order = appOrder;
        const orderIdentities = order.map(id => pinIdentity(id));
        const ranks = new Map();
        for (const group of visibleGroups) {
            const identity = pinIdentity(group.desktopEntry ? group.desktopEntry.id : group.id);
            const index = order.findIndex((id, i) => id === group.id || orderIdentities[i] === identity);
            ranks.set(group, {
                    "pinned": group.folder || pinnedApps.indexOf(identity) >= 0,
                    "order": index < 0 ? order.length : index
                });
        }
        visibleGroups.sort((a, b) => {
                const aRank = ranks.get(a), bRank = ranks.get(b);
                const sectionDifference = Number(bRank.pinned) - Number(aRank.pinned);
                if (sectionDifference !== 0)
                    return sectionDifference;
                // Running apps keep the order their windows opened in. A drag
                // (moveGroup) and a new window both rewrite openOrder.
                if (!aRank.pinned) {
                    const aOpen = root.openOrder.indexOf(a.id), bOpen = root.openOrder.indexOf(b.id);
                    const openDifference = (aOpen < 0 ? root.openOrder.length : aOpen) - (bOpen < 0 ? root.openOrder.length : bOpen);
                    if (openDifference !== 0)
                        return openDifference;
                }
                const configuredDifference = aRank.order - bRank.order;
                if (configuredDifference !== 0)
                    return configuredDifference;
                const observedAi = observedOrder.indexOf(a.id), observedBi = observedOrder.indexOf(b.id);
                const observedDifference = (observedAi < 0 ? observedOrder.length : observedAi) - (observedBi < 0 ? observedOrder.length : observedBi);
                return observedDifference !== 0 ? observedDifference : discoveryIndexes[a.id] - discoveryIndexes[b.id];
            });
        // A group that gained a window since the last pass moves behind every
        // other unpinned group, in the order its newest windows opened. Until
        // start-up has settled the serials are only recorded, so the saved
        // order survives a restart.
        const bumped = [];
        for (const group of visibleGroups) {
            if (group.folder || ranks.get(group).pinned || group.exiting)
                continue;
            const newest = root.newestWindowSerial(group);
            if (root.startupReady && newest > (root.groupNewestSerial[group.id] || 0))
                bumped.push({
                        "newest": newest,
                        "group": group
                    });
            root.groupNewestSerial[group.id] = newest;
        }
        if (bumped.length > 0) {
            bumped.sort((a, b) => a.newest - b.newest);
            for (const entry of bumped)
                visibleGroups.splice(visibleGroups.indexOf(entry.group), 1);
            for (const entry of bumped)
                visibleGroups.push(entry.group);
        }
        if (root.startupReady)
            root.openOrder = visibleGroups.filter(group => !group.folder && !ranks.get(group).pinned).map(group => group.id);
        for (const group of visibleGroups) {
            const previousGroup = previousGroupsById[group.id];
            if (previousGroup) {
                const previousWindows = previousGroup.windows;
                const discoveredWindows = group.windows.slice();
                group.windows.sort((a, b) => {
                        const ai = previousWindows.indexOf(a), bi = previousWindows.indexOf(b);
                        return (ai < 0 ? previousWindows.length : ai) - (bi < 0 ? previousWindows.length : bi) || discoveredWindows.indexOf(a) - discoveredWindows.indexOf(b);
                    });
            }
            group.entering = root.startupReady && !previousIds[group.id];
        }
        const nextObservedOrder = observedOrder.slice();
        for (const group of visibleGroups) {
            if (nextObservedOrder.indexOf(group.id) < 0)
                nextObservedOrder.push(group.id);
        }
        root.observedGroupOrder = nextObservedOrder;
        // Keep a departing group's slot until its animation finishes. This
        // is the same ordered model used for layout and drag indices.
        for (let index = 0; index < previousGroups.length; index++) {
            if (!root.startupReady)
                break;
            const previous = previousGroups[index];
            if (groupIndexes[previous.id] !== undefined) {
                delete root.exitStartedAt[previous.id];
                continue;
            }
            if (root.exitStartedAt[previous.id] === undefined)
                root.exitStartedAt[previous.id] = Date.now();
            visibleGroups.splice(Math.min(index, visibleGroups.length), 0, {
                    "id": previous.id,
                    "desktopEntry": previous.desktopEntry,
                    "displayName": previous.displayName,
                    "windows": [],
                    "entering": false,
                    "exiting": true,
                    "folder": previous.folder === true
                });
        }
        // Retiring slots also belong to their section, including an idle app
        // that has just been unpinned and is animating out.
        // QML's sort can shuffle equal entries. Partition without sorting
        // again so the user's saved order survives within each section.
        root.appGroups = visibleGroups.filter(group => root.isPinned(group)).concat(visibleGroups.filter(group => !root.isPinned(group)));
        root.updateDockSize();
        root.appGroupsInitialised = true;
        const layoutKey = JSON.stringify([visibleGroups.map(group => group.id), root.iconSize, root.pinnedGroupCount, root.preferences.layout?.dock]);
        if (!root.startupReady && layoutKey !== root.startupLayoutKey) {
            root.startupLayoutKey = layoutKey;
            startupSettle.restart();
        }
        if (root.startupReady && JSON.stringify(previousGroups.map(group => group.id)) !== JSON.stringify(visibleGroups.map(group => group.id)))
            orderCache.restart();
    }

    // When each departing slot started to leave. A slot normally ends with its
    // own animation. The sweep below bounds that: an animation that never
    // finishes must not leave an empty slot, and its gap, in the dock.
    property var exitStartedAt: ({})
    function finishGroupExit(id) {
        // A reopened app can reverse its departure before this callback.
        if (!root.appGroups.some(group => group.id === id && group.exiting))
            return;
        if (root.draggedId.length > 0)
            root.cancelDrag();
        delete root.exitStartedAt[id];
        root.appGroups = root.appGroups.filter(group => group.id !== id || !group.exiting);
    }

    Timer {
        id: exitSweep
        interval: 500
        repeat: true
        running: root.appGroups.some(group => group.exiting)
        onTriggered: {
            const limit = Theme.reducedMotion ? 0 : Theme.motion * 3 + 400;
            for (const group of root.appGroups) {
                if (group.exiting && Date.now() - (root.exitStartedAt[group.id] || 0) > limit)
                    root.finishGroupExit(group.id);
            }
        }
    }

    Component {
        id: applicationLaunchProcess
        Process {
            property string groupId: ""
            property int serial: 0
            property string diagnostic: ""
            stdout: SplitParser {
                onRead: data => {
                    if (!data.startsWith("BINGUX_LAUNCH_ERROR "))
                        return;
                    try {
                        const error = JSON.parse(data.slice(20));
                        root.failLaunch(groupId, serial, error.message);
                    } catch (error) {
                        console.warn("Invalid launch result:", error);
                    }
                }
            }
            stderr: SplitParser {
                onRead: data => {
                    diagnostic = (diagnostic + "\n" + data).slice(-2000);
                }
            }
            onExited: (code, status) => {
                if (code !== 0)
                    root.failLaunch(groupId, serial, diagnostic.trim() || "The application launch service failed.");
                if (code !== 0 && root.pendingLaunchGroupId === groupId) {
                    pendingLaunchTimer.stop();
                    root.pendingLaunchGroupId = "";
                }
                destroy();
            }
        }
    }

    LaunchActivation {
        id: launchActivation
    }

    function withLaunchActivation(source, dispatch) {
        // Only real input handlers supply their item. In particular, IPC calls
        // must not borrow the shell's last input serial to request activation.
        if (source)
            launchActivation.request(source, (token, reason) => dispatch(token));
        else
            dispatch("");
    }

    function applicationLaunchCommand(desktopId, options, token) {
        const helper = Quickshell.env("BINGUX_APP_LAUNCHER_HELPER");
        const command = (helper ? [helper] : Helper.command("launch-application")).concat(options);
        if (token)
            command.push("--activation-token=" + token);
        return command.concat(["--", desktopId]);
    }

    function launchAction(group, actionId, source) {
        if (!SessionServices.allows("launch"))
            return;
        const desktopId = group.desktopEntry.id;
        root.withLaunchActivation(source, token => {
                Quickshell.execDetached(root.applicationLaunchCommand(desktopId, ["--notify-errors", "--action=" + actionId], token));
            });
    }

    function launch(group, newWindow, source) {
        if (!SessionServices.allows("launch"))
            return;
        const serial = ++root.launchSequence;
        root.clearLaunchFailure(group.id);
        root.launchAttempts = Object.assign({}, root.launchAttempts, {
                [group.id]: {
                    "serial": serial,
                    "name": group.desktopEntry?.name || group.id,
                    "windows": (group.windows || []).slice(),
                    "deadline": Date.now() + Theme.dockLaunchTimeout
                }
            });
        if (!group.desktopEntry) {
            root.failLaunch(group.id, serial, "The installed application could not be found. It may have been removed.");
            return;
        }
        if (root.pendingLaunchToplevel) {
            root.removeToplevelAssociation(root.pendingLaunchToplevel);
            root.pendingLaunchToplevel = null;
        }
        root.pendingLaunchGroupId = group.id;
        LaunchFeedback.end(root.launchFeedbackToken);
        // Capture the input context before the asynchronous feedback call.
        root.withLaunchActivation(source, token => {
                const attempt = root.launchAttempts[group.id];
                if (root.pendingLaunchGroupId !== group.id || !attempt || attempt.serial !== serial)
                    return;
                root.launchFeedbackToken = LaunchFeedback.begin(group.id, () => {
                        // The menu can cancel while either activation or feedback is
                        // queued. Do not dispatch the application after that.
                        const current = root.launchAttempts[group.id];
                        if (root.pendingLaunchGroupId !== group.id || !current || current.serial !== serial)
                            return;
                        const options = newWindow ? ["--dock-feedback", "--new-window"] : ["--dock-feedback"];
                        const process = applicationLaunchProcess.createObject(root, {
                                "command": root.applicationLaunchCommand(group.desktopEntry.id, options, token),
                                "groupId": group.id,
                                "serial": serial
                            });
                        process.running = true;
                    });
            });
        pendingLaunchTimer.restart();
        root.dismissTooltip();
        animateLaunchFor(group.id);
    }

    function activeWindow(group) {
        // Prefer the compositor's focused identity over per-window state,
        // which can arrive in separate protocol updates.
        const focused = ToplevelManager.activeToplevel;
        if (focused)
            return !focused.minimized && group.windows.indexOf(focused) >= 0 ? focused : null;
        const activated = group.windows.find(window => window && window.activated && !window.minimized);
        if (activated)
            return activated;
        // Clicking a shell surface may briefly clear keyboard focus. Keep
        // that click a minimise action, rather than restoring another window.
        const previous = root.lastActiveWindow;
        return previous && !previous.minimized && group.windows.indexOf(previous) >= 0 ? previous : null;
    }

    function preferredWindow(group) {
        return root.activeWindow(group) || root.windowFocusHistory.find(window => group.windows.indexOf(window) >= 0) || group.windows[0];
    }

    function lastMinimisedWindow(group) {
        if (!group || !group.windows)
            return null;
        // The history is newest-first and spans all applications. Restrict it
        // to this group so dock activation always restores the window that was
        // most recently minimised for the app under the pointer.
        return root.minimisedWindowHistory.find(candidate => candidate && candidate.minimized && group.windows.indexOf(candidate) >= 0) || group.windows.find(candidate => candidate && candidate.minimized) || null;
    }

    function toggleGroup(group, source) {
        if (!group || !group.windows)
            return;
        if (group.windows.length === 0) {
            root.launch(group, false, source);
            return;
        }
        const active = root.activeWindow(group);
        if (active) {
            root.groupRestoreTargets = Object.assign({}, root.groupRestoreTargets, {
                    [group.id]: active
                });
            // Record synchronously as well as through onMinimizedChanged. A
            // second click or wheel event can arrive before the protocol emits
            // the property change, and should still restore this exact window.
            const remaining = root.minimisedWindowHistory.filter(window => window && window !== active);
            root.minimisedWindowHistory = [active].concat(remaining);
            // Hide the other windows first so minimising the focused window
            // cannot expose another window from this app.
            for (const window of group.windows) {
                if (window && window !== active)
                    window.minimized = true;
            }
            active.minimized = true;
            return;
        }

        // With no active window, restore the newest minimised window before
        // consulting focus history. This is the click-side of the dock rule:
        // clicking a minimised group brings back its last minimised window.
        const minimised = root.lastMinimisedWindow(group);
        if (minimised) {
            const remainingTargets = Object.assign({}, root.groupRestoreTargets);
            delete remainingTargets[group.id];
            root.groupRestoreTargets = remainingTargets;
            root.minimisedWindowHistory = root.minimisedWindowHistory.filter(window => window && window !== minimised);
            minimised.minimized = false;
            minimised.activate();
            return;
        }

        // Focus may be temporarily clear while a shell surface owns the
        // pointer. Retain the old fallback for that transient state.
        const remembered = root.groupRestoreTargets[group.id];
        const window = (remembered && group.windows.indexOf(remembered) >= 0 ? remembered : null) || root.preferredWindow(group);
        if (!window)
            return;
        const remainingTargets = Object.assign({}, root.groupRestoreTargets);
        delete remainingTargets[group.id];
        root.groupRestoreTargets = remainingTargets;
        window.minimized = false;
        window.activate();
    }

    function cycleGroup(group, delta) {
        // A wheel gesture cycles windows, but a minimised window is always the
        // first restore target. This prevents scrolling from jumping to the
        // last-focused window when the group has a known minimisation history.
        if (!group || !group.windows || group.windows.length === 0)
            return;
        const minimised = root.lastMinimisedWindow(group);
        if (minimised) {
            root.minimisedWindowHistory = root.minimisedWindowHistory.filter(window => window && window !== minimised);
            minimised.minimized = false;
            minimised.activate();
            return;
        }
        // A background app has no selected indicator. Reveal its remembered
        // window first, just as for minimise; only a focused app advances.
        const activeIndex = group.windows.indexOf(ToplevelManager.activeToplevel);
        const direction = delta > 0 ? -1 : 1;
        const next = activeIndex < 0 ? root.preferredWindow(group) : group.windows[(activeIndex + direction + group.windows.length) % group.windows.length];
        if (next) {
            next.minimized = false;
            next.activate();
        }
    }

    function scrollDock(delta) {
        const extent = Math.max(0, dockLiveWidgets.contentWidth - dockLiveWidgets.width);
        if (!delta || extent === 0)
            return false;
        dockLiveWidgets.cancelFlick();
        const origin = dockLiveWidgets.originX || 0;
        dockLiveWidgets.contentX = origin + Math.max(0, Math.min(extent, dockLiveWidgets.contentX - origin - delta));
        return true;
    }

    exclusiveZone: implicitHeight
    implicitHeight: root.itemSize + 16 + Theme.dockPadding * 2
    mask: Region {
        item: root.draggedId.length > 0 ? dragCapture : dockInputArea
    }
    color: "transparent"
    surfaceFormat.opaque: false
    WlrLayershell.layer: DesktopEditing.active ? WlrLayer.Overlay : WlrLayer.Top
    margins.bottom: DesktopEditing.active ? 64 : 0
    Behavior on margins.bottom  {
        NumberAnimation {
            duration: Theme.reducedMotion ? 0 : 220
            easing.type: Easing.OutCubic
        }
    }
    WlrLayershell.namespace: "bingux-dock"
    // Input padding stays transparent; only the visible material requests blur.
    BackgroundEffect {
        id: standardDockBlur
        target: dockSurface
        radius: dockSurface.radius
    }

    BlurRegion {
        enabled: !Theme.softwareRendering && !standardDockBlur.available
        window: root
        surfaceNamespace: "bingux-dock"
        region: dockSurface.visible ? Qt.rect(dockSurface.x, dockSurface.y, dockSurface.width, dockSurface.height) : Qt.rect(0, 0, 0, 0)
    }
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.None
    Component.onCompleted: {
        root.updateDockSize();
        root.observedGroupOrder = dockState.observedOrder.slice();
        startupDeadline.start();
        root.rememberFocusedWindow();
        root.refreshAppGroups();
    }

    Item {
        id: dragCapture
        anchors.fill: parent
        visible: root.draggedId.length > 0
        z: 100

        MouseArea {
            id: dragCaptureMouse
            anchors.fill: parent
            acceptedButtons: Qt.LeftButton | Qt.MiddleButton | Qt.RightButton
            hoverEnabled: true
            onPositionChanged: mouse => {
                if (root.draggedId)
                    root.updateFolderDrag(dragCaptureMouse, mouse);
            }
            onReleased: mouse => {
                root.updateFolderDrag(dragCaptureMouse, mouse);
                root.finishDrag();
            }
            onCanceled: root.cancelDrag()
        }
    }

    function finishDrag() {
        if (root.settlingDrag)
            return;
        const id = root.draggedId;
        const folderTarget = root.folderDropId || (root.folderById(root.folderHoverId) ? root.folderHoverId : root.folderHoverReady ? root.folderHoverId : "");
        const folder = root.folderById(folderTarget);
        if (id && folder) {
            const insertIndex = root.folderDropIndex < 0 ? folder.apps.length : root.folderDropIndex;
            if (root.addToFolder(id, folderTarget, insertIndex)) {
                root.cancelDrag();
                if (folderPopup)
                    folderPopup.page = DockFolders.pageOf(insertIndex);
                return;
            }
        }
        if (id && folderTarget && root.createFolder(id, folderTarget)) {
            const createdId = root.openFolderId;
            root.cancelDrag();
            Qt.callLater(() => {
                    root.refreshAppGroupsNow();
                    // A new folder opens with its name selected.
                    root.openFolder(createdId, "rename");
                });
            return;
        }
        const target = root.dropIndex;
        const source = root.groupIndex(id);
        if (id.length === 0 || source < 0 || target < 0 || target >= root.appGroups.length) {
            root.cancelDrag();
            return;
        }
        previewDelay.stop();
        root.previewIndex = target;
        root.settlingId = id;
        root.settlingTarget = target;
        root.settleOffset = root.dragOffset;
        root.settlingDrag = true;
        root.dragLift = 0;
        settleAnimation.from = root.dragOffset;
        settleAnimation.to = slotPosition(target, previewPinnedCount) - slotPosition(source, pinnedGroupCount);
        settleAnimation.restart();
    }

    function completeDrag() {
        if (!root.settlingDrag)
            return;
        const id = root.settlingId;
        const target = root.settlingTarget;
        root.committingReorder = true;
        if (id.length > 0 && target >= 0 && target < root.appGroups.length)
            root.moveGroup(id, target, root.dropPinned);

        // Keep the released icon at the destination while the model reorder
        // is applied, then remove the temporary drag transform in one frame.
        root.dragOffset = 0;
        root.settlingDrag = false;
        root.settlingId = "";
        root.settlingTarget = -1;
        root.settleOffset = 0;
        root.draggedId = "";
        root.dragLift = 0;
        root.dropIndex = -1;
        root.previewIndex = -1;
        Qt.callLater(() => {
                root.committingReorder = false;
            });
    }

    function cancelDrag() {
        folderHoverDelay.stop();
        if (folderPopup)
            folderPopup.stopDragPaging();
        root.folderHoverId = "";
        root.folderHoverReady = false;
        root.folderDropId = "";
        root.folderDropIndex = -1;
        settleAnimation.stop();
        root.settlingDrag = false;
        root.settlingId = "";
        root.settlingTarget = -1;
        root.settleOffset = 0;
        root.draggedId = "";
        root.dragLift = 0;
        root.dragOffset = 0;
        root.dropIndex = -1;
        root.previewIndex = -1;
    }

    NumberAnimation {
        id: settleAnimation
        target: root
        property: "settleOffset"
        duration: Theme.reducedMotion ? 0 : (180)
        easing.type: Easing.OutCubic
        onFinished: root.completeDrag()
    }

    Timer {
        id: pendingLaunchTimer

        interval: Theme.dockLaunchTimeout
        repeat: false
        onTriggered: {
            if (root.pendingLaunchToplevel) {
                root.removeToplevelAssociation(root.pendingLaunchToplevel);
                root.pendingLaunchToplevel = null;
            }
            root.pendingLaunchGroupId = "";
            root.refreshAppGroups();
        }
    }

    anchors {
        bottom: true
        left: true
        right: true
    }

    Item {
        id: dockInputArea
        x: dockSurface.x
        y: dockSurface.y
        width: dockSurface.visible ? dockSurface.width : 0
        height: root.height - y
    }

    Rectangle {
        id: dockSurface
        readonly property real itemPadding: Math.max(0, (height - root.itemSize) / 2)
        readonly property real bottomGap: Math.max(0, root.height - y - height)
        onXChanged: rectangleUpdate.restart()
        onYChanged: rectangleUpdate.restart()

        anchors.verticalCenter: parent.verticalCenter
        anchors.verticalCenterOffset: root.enterOffset
        x: root.preferences.dockAlignment === "left" ? Theme.padding : root.preferences.dockAlignment === "right" ? root.width - width - Theme.padding : (root.width - width) / 2
        width: Math.min(root.width - Theme.padding * 2, Math.max(DesktopEditing.active ? (dockEmptyHint.visible ? 240 : root.itemSize + 16) : 0, dockRow.implicitWidth + dockSurface.itemPadding * 2))
        height: root.itemSize + 16
        radius: Theme.shellRadius
        color: Theme.shellSurface
        border.width: 1
        border.color: Theme.outline
        PanelOutline {
            surface: dockSurface
        }
        // The empty dock in edit mode says where to drop, as the sidebar does.
        StateMessage {
            id: dockEmptyHint
            objectName: "dockEmptyHint"
            anchors.fill: parent
            fill: true
            compact: true
            visible: DesktopEditing.active && root.appGroups.length === 0 && (root.preferences.layout?.dock.length || 0) === 0
            iconName: "list-add-symbolic"
            title: "Drop apps here"
        }
        visible: DesktopEditing.active || root.appGroups.length > 0 || (root.preferences.layout?.dock.length || 0) > 0

        Flickable {
            id: dockLiveWidgets
            objectName: "dockLiveWidgets"
            enabled: !DesktopEditing.active
            opacity: DesktopEditing.active ? 0.68 : 1
            anchors.fill: parent
            anchors.leftMargin: dockSurface.itemPadding
            anchors.rightMargin: dockSurface.itemPadding
            // Keep bottom-edge input inside the clipped viewport.
            anchors.bottomMargin: -dockSurface.bottomGap
            onContentXChanged: rectangleUpdate.restart()
            contentWidth: dockRow.implicitWidth
            contentHeight: height
            clip: true
            interactive: root.draggedId.length === 0 && contentWidth > width
            boundsBehavior: Flickable.StopAtBounds
            WheelHandler {
                target: null
                acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
                acceptedModifiers: Qt.KeyboardModifierMask
                onWheel: event => {
                    const delta = event.pixelDelta.x || event.angleDelta.x || event.pixelDelta.y || event.angleDelta.y;
                    if (!root.scrollDock(delta))
                        event.accepted = false;
                    else
                        event.accepted = true;
                }
            }
            Rectangle {
                objectName: "dockSectionDivider"
                // Use the section's extent. A cached delegate at the boundary
                // becomes the wrong anchor when ScriptModel moves that icon.
                x: (root.draggedId ? root.previewPinnedCount * root.itemSize : dockRow.sectionWidths.width) + Math.max(0, root.previewPinnedCount - 1) * dockRow.spacing + (dockRow.sectionGap + dockRow.spacing) / 2 - width / 2
                y: (dockSurface.height - height) / 2
                width: 1
                height: root.itemSize / 2
                radius: width / 2
                color: Theme.outline
                opacity: root.draggedId ? (root.previewPinnedCount > 0 && root.previewPinnedCount < root.appGroups.length ? 1 : 0) : dockRow.sectionPresence
                visible: opacity > 0
            }
            RowLayout {
                id: dockRow
                height: dockSurface.height
                spacing: Theme.spaceSmall
                readonly property size sectionWidths: {
                    let pinned = 0, running = 0;
                    for (let index = 0; index < dockItems.count; index++) {
                        const item = dockItems.itemAt(index);
                        if (!item)
                            continue;
                        if (index < root.pinnedGroupCount)
                            pinned += item.transitionProgress;
                        else
                            running += item.transitionProgress;
                    }
                    return Qt.size(pinned * root.itemSize, running * root.itemSize);
                }
                readonly property real sectionPresence: Math.min(1, sectionWidths.width / root.itemSize, sectionWidths.height / root.itemSize)
                readonly property real sectionGap: Theme.padding * sectionPresence

                Repeater {
                    id: dockItems
                    onCountChanged: root.updateDockSize()
                    model: ScriptModel {
                        // Keep metadata updates out of reorder operations so each
                        // app retains its button and animation state while moving.
                        values: root.appGroups.map(group => ({
                                        "id": group.id
                                    }))
                        objectProp: "id"
                    }

                    delegate: Item {
                        id: dockButton

                        required property var modelData
                        readonly property var currentGroup: root.appGroups.find(group => group.id === modelData.id) ?? {
                            "id": modelData.id,
                            "desktopEntry": null,
                            "windows": []
                        }
                        required property int index
                        property var appMenu: null
                        property bool menuOpen: false
                        function ensureMenu() {
                            if (!appMenu)
                                appMenu = root.createAppMenu(dockButton, dockIcon);
                            return appMenu;
                        }
                        onMenuOpenChanged: {
                            const menu = menuOpen ? ensureMenu() : appMenu;
                            if (menu)
                                menu.visible = menuOpen;
                            else if (menuOpen)
                                menuOpen = false;
                        }
                        property bool entering: false
                        readonly property bool exiting: currentGroup.exiting === true
                        property bool presenceReady: false
                        property real transitionProgress: 1
                        property int slideDirection: 1
                        // At zero slot width, align with the neighbouring icon's centre.
                        readonly property real slideOffset: slideDirection * (root.itemSize / 2 + Theme.spaceSmall) * (1 - transitionProgress)
                        enabled: !exiting
                        onExitingChanged: {
                            if (!presenceReady)
                                return;
                            if (exiting) {
                                menuOpen = false;
                                if (root.tooltipOwner === dockButton)
                                    root.dismissTooltip();
                            }
                            animatePresence(exiting ? 0 : 1);
                        }
                        function animatePresence(destination) {
                            // Keep the direction when reversing an unfinished transition.
                            if (transitionProgress === 1)
                                slideDirection = dockItems.count < 2 ? 0 : index < (dockItems.count - 1) / 2 ? 1 : -1;
                            presenceAnimation.stop();
                            entering = destination === 1;
                            presenceAnimation.from = transitionProgress;
                            presenceAnimation.to = destination;
                            presenceAnimation.start();
                        }
                        function publishRectangle() {
                            if (appMenu && appMenu.visible)
                                appMenu.updateAnchor();
                            const position = dockIcon.mapToItem(root.contentItem, 0, 0);
                            const rect = root.visible ? Qt.rect(Math.round(position.x), Math.round(position.y), dockIcon.width, dockIcon.height) : Qt.rect(0, 0, 0, 0);
                            for (const window of currentGroup.windows) {
                                if (window && typeof window.setRectangle === "function")
                                    window.setRectangle(root, rect);
                            }
                        }
                        function animateLaunch() {
                            launchOverlay.play(dockIcon);
                        }
                        readonly property bool playingAudio: dockIcon.playingAudio
                        readonly property alias folderPreview: folderIcon
                        readonly property var appNotifications: dockIcon.appNotifications
                        readonly property int notificationCount: dockIcon.notificationCount
                        readonly property string tooltipText: currentGroup.folder ? (root.folderById(currentGroup.id)?.name || "Folder") : dockIcon.tooltipText + (root.launchFailures[currentGroup.id] ? " - Could not open; click to retry" : "")
                        property bool active: {
                            for (let index = 0; index < currentGroup.windows.length; index++) {
                                if (currentGroup.windows[index] && currentGroup.windows[index].activated)
                                    return true;
                            }
                            return false;
                        }

                        Layout.preferredWidth: root.itemSize * dockButton.transitionProgress
                        Layout.preferredHeight: root.itemSize
                        Layout.rightMargin: index === root.pinnedGroupCount - 1 ? dockRow.sectionGap : 0
                        z: root.draggedId === modelData.id ? 2 : entering || exiting ? 0 : 1
                        transform: [
                            Translate {
                                x: root.draggedId === dockButton.currentGroup.id ? (root.settlingDrag && root.settlingId === dockButton.currentGroup.id ? root.settleOffset : root.dragOffset) : 0
                            },
                            ReorderSlide {
                                id: reorderTransform
                                x: root.folderHoverId === dockButton.currentGroup.id ? 0 : root.liveReorderShift(dockButton.index, dockButton.currentGroup.id)
                                animate: !root.committingReorder
                            }
                        ]
                        transformOrigin: Item.Center
                        scale: root.draggedId === dockButton.currentGroup.id ? 1.06 : 1
                        Behavior on scale  {
                            enabled: !dockButton.entering && !dockButton.exiting
                            NumberAnimation {
                                duration: Theme.reducedMotion ? 0 : (Theme.motion)
                                easing.type: Easing.OutCubic
                            }
                        }
                        // Finish fading during the first third of the slide, before
                        // the departing icon reaches its neighbour.
                        readonly property real presenceOpacity: exiting ? Math.max(0, (transitionProgress - 0.7) / 0.3) : transitionProgress
                        opacity: presenceOpacity * (root.draggedId === modelData.id && dockButton.currentGroup.desktopEntry ? 1 - root.dragLift : root.draggedId.length > 0 && root.draggedId !== modelData.id ? 0.65 : 1)
                        Behavior on opacity  {
                            enabled: !dockButton.entering && !dockButton.exiting && root.draggedId !== dockButton.currentGroup.id
                            NumberAnimation {
                                duration: Theme.reducedMotion ? 0 : (Theme.motion)
                                easing.type: Easing.OutCubic
                            }
                        }
                        activeFocusOnTab: true
                        Accessible.role: Accessible.Button
                        Accessible.name: currentGroup.folder ? (root.folderById(currentGroup.id)?.name || "Folder") : currentGroup.desktopEntry ? currentGroup.desktopEntry.name : currentGroup.displayName || currentGroup.id
                        Accessible.description: (currentGroup.folder ? "Folder with " + (root.folderById(currentGroup.id)?.apps.length || 0) + " apps. " : "") + (playingAudio ? "Playing audio. " : "") + (notificationCount > 0 ? notificationCount + " notifications" : "")
                        Keys.onReturnPressed: currentGroup.folder ? root.openFolder(currentGroup.id, "keyboard") : root.toggleGroup(currentGroup, dockButton)
                        Keys.onSpacePressed: currentGroup.folder ? root.openFolder(currentGroup.id, "keyboard") : root.toggleGroup(currentGroup, dockButton)
                        Keys.onLeftPressed: event => {
                            if (event.modifiers & Qt.ControlModifier)
                                root.moveGroup(modelData.id, index - 1);
                        }
                        Keys.onRightPressed: event => {
                            if (event.modifiers & Qt.ControlModifier)
                                root.moveGroup(modelData.id, index + 1);
                        }
                        NumberAnimation {
                            id: presenceAnimation
                            target: dockButton
                            property: "transitionProgress"
                            from: 0
                            to: 1
                            duration: Theme.reducedMotion ? 0 : Theme.motion * 3
                            easing.type: dockButton.exiting ? Easing.InOutCubic : Easing.OutCubic
                            onFinished: {
                                dockButton.entering = false;
                                if (dockButton.exiting)
                                    Qt.callLater(root.finishGroupExit, dockButton.currentGroup.id);
                            }
                        }
                        Component.onCompleted: {
                            presenceReady = true;
                            // Entry motion belongs to this delegate's lifetime,
                            // not to later title/window-count model updates.
                            if (currentGroup.entering) {
                                dockButton.entering = true;
                                slideDirection = root.appGroups.length < 2 ? 0 : index < (root.appGroups.length - 1) / 2 ? 1 : -1;
                                transitionProgress = 0;
                                animatePresence(1);
                            }
                            // A delegate can be created for a slot that is already
                            // leaving. onExitingChanged never fires for that first
                            // value, so start the exit here or the slot stays.
                            if (exiting) {
                                menuOpen = false;
                                animatePresence(0);
                            }
                        }
                        Timer {
                            id: tooltipDelay
                            interval: Theme.tooltipDelay
                            running: dockMouse.containsMouse && root.draggedId.length === 0 && !dockButton.menuOpen && !dockButton.entering
                            onTriggered: {
                                root.showTooltip(dockButton);
                            }
                        }

                        Item {
                            id: buttonVisual
                            width: root.itemSize
                            height: root.itemSize
                            x: (dockButton.width - width) / 2 + dockButton.slideOffset
                            anchors.verticalCenter: parent.verticalCenter

                            Rectangle {
                                radius: Theme.insetRadius(dockSurface.radius, dockSurface.itemPadding)
                                color: dockMouse.pressed ? Theme.pressed : dockMouse.containsMouse || dockButton.activeFocus || dockButton.menuOpen ? Theme.hover : dockButton.active ? Theme.elevated : "transparent"

                                anchors {
                                    fill: parent
                                    margins: 0
                                }
                            }
                            Rectangle {
                                anchors.fill: parent
                                radius: Theme.insetRadius(dockSurface.radius, dockSurface.itemPadding)
                                border.width: 2
                                border.color: Theme.accent
                                color: "transparent"
                                property real pulse: 1
                                opacity: root.draggedId && root.folderHoverId === dockButton.currentGroup.id && !dockButton.currentGroup.folder ? pulse : 0
                                SequentialAnimation on pulse  {
                                    running: root.draggedId && root.folderHoverId === dockButton.currentGroup.id && !dockButton.currentGroup.folder && !Theme.reducedMotion
                                    loops: Animation.Infinite
                                    NumberAnimation {
                                        to: 0.3
                                        duration: Theme.reducedMotion ? 0 : (170)
                                    }
                                    NumberAnimation {
                                        to: 1
                                        duration: Theme.reducedMotion ? 0 : (170)
                                    }
                                }
                            }

                            AppIcon {
                                id: dockIcon
                                visible: !dockButton.currentGroup.folder
                                objectName: "dockApplicationIcon"
                                additionalBadges: [failureBadge, pinBadge]
                                showSteamBadge: true
                                presentation: DesktopLayout.presentation(root.preferences, "app:" + root.pinIdentity(dockButton.currentGroup.desktopEntry?.id || dockButton.currentGroup.id), "dock", dockButton.currentGroup.desktopEntry?.name || dockButton.currentGroup.id, dockButton.currentGroup.desktopEntry?.icon || "application-x-executable", true, false)
                                implicitSize: root.iconSize
                                opacity: root.launchFailures[dockButton.currentGroup.id] ? 0.5 : 1
                                layer.enabled: !!root.launchFailures[dockButton.currentGroup.id] && !Theme.softwareRendering
                                layer.effect: MultiEffect {
                                    saturation: -1
                                }
                                group: dockButton.currentGroup
                                activeStreams: root.activity.activeStreams
                                notificationIndex: root.notificationIndex

                                anchors {
                                    centerIn: parent
                                }
                            }
                            DockFolderIcon {
                                id: folderIcon
                                visible: !!dockButton.currentGroup.folder
                                anchors.centerIn: parent
                                iconSize: root.iconSize
                                dock: root
                                folder: root.folderById(dockButton.currentGroup.id)
                                contentsHidden: !!folderPopup && folderPopup.previewHidden && root.openFolderId === dockButton.currentGroup.id
                                activeAppId: root.activeFolderApp(dockButton.currentGroup.id)
                                highlighted: ((root.folderHoverId === dockButton.currentGroup.id || root.folderDropId === dockButton.currentGroup.id) && root.draggedId.length > 0) || root.memberDropId === dockButton.currentGroup.id
                            }

                            DockBadge {
                                id: failureBadge
                                anchors.left: dockIcon.left
                                anchors.bottom: dockIcon.bottom
                                shown: !!root.launchFailures[dockButton.currentGroup.id]
                                iconName: "dialog-warning-symbolic"
                                color: Theme.danger
                                foreground: "#161616"
                            }

                            DockBadge {
                                id: pinBadge
                                objectName: "dockPinPreview"
                                anchors.left: dockIcon.left
                                anchors.top: dockIcon.top
                                anchors.margins: -Theme.spaceSmall
                                shown: root.draggedId === dockButton.currentGroup.id && root.dropPinned && !root.isPinned(dockButton.currentGroup)
                                iconName: "view-pin-symbolic"
                                color: dockIcon.accentColor
                                foreground: dockIcon.accentForeground
                            }

                            DockWindowIndicators {
                                id: windowIndicators
                                launching: !!root.launchAttempts[dockButton.currentGroup.id]
                                windows: dockButton.currentGroup.windows
                                anchors.bottom: parent.bottom
                                anchors.bottomMargin: -3
                                anchors.horizontalCenter: parent.horizontalCenter
                            }
                        }

                        MouseArea {
                            id: dockMouse

                            anchors.fill: parent
                            anchors.topMargin: -dockSurface.itemPadding
                            anchors.bottomMargin: -(dockSurface.itemPadding + dockSurface.bottomGap)
                            enabled: !dockButton.entering
                            acceptedButtons: Qt.LeftButton | Qt.MiddleButton | Qt.RightButton
                            cursorShape: Qt.ArrowCursor
                            hoverEnabled: true
                            preventStealing: true
                            onEntered: {
                                root.tooltipEntered(dockButton);
                            }
                            onExited: {
                                tooltipDelay.stop();
                                root.leaveTooltip(dockButton);
                            }
                            property double lastScroll: 0
                            property real pressX: 0
                            property real pressY: 0
                            property bool moved: false
                            onPressed: function (mouse) {
                                pressX = mouse.x;
                                pressY = mouse.y;
                                moved = false;
                                root.dismissTooltip();
                            }
                            onPositionChanged: function (mouse) {
                                if (!(pressedButtons & Qt.LeftButton))
                                    return;
                                const offset = mouse.x - pressX + (root.draggedId === dockButton.currentGroup.id ? root.dragOffset : 0);
                                if (!moved && Math.hypot(offset, mouse.y - pressY) < 8)
                                    return;
                                // The icon moves when dragOffset changes. Save the
                                // event's dock position before changing its transform.
                                const point = dockMouse.mapToItem(root.contentItem, mouse.x, mouse.y);
                                moved = true;
                                root.draggedId = dockButton.currentGroup.id;
                                root.dragOffset = offset;
                                root.dropIndex = root.dragDestination(dockButton.currentGroup.id, offset);
                                if (root.previewIndex < 0)
                                    root.previewIndex = root.dropIndex;
                                root.updateFolderDrag(root.contentItem, point);
                            }
                            onReleased: function (mouse) {
                                if (moved) {
                                    root.updateFolderDrag(dockMouse, mouse);
                                    root.finishDrag();
                                } else
                                    root.cancelDrag();
                            }
                            onCanceled: if (!dragCaptureMouse.pressed)
                                root.cancelDrag()
                            onClicked: function (mouse) {
                                if (moved)
                                    return;
                                root.applicationInteracted();
                                if (dockButton.currentGroup.folder) {
                                    if (mouse.button === Qt.RightButton) {
                                        const point = root.screenPoint(dockButton, dockButton.width / 2, 0);
                                        root.openFolderMenu(dockButton.currentGroup.id, point.x, point.y);
                                    } else if (mouse.button === Qt.LeftButton) {
                                        if (root.openFolderId === dockButton.currentGroup.id && root.folderPopup?.visible)
                                            root.folderPopup.visible = false;
                                        else
                                            root.openFolder(dockButton.currentGroup.id);
                                    }
                                    return;
                                }
                                if (mouse.button === Qt.LeftButton) {
                                    const action = root.preferences.dockClick || "toggle";
                                    if (action === "launch")
                                        root.launch(dockButton.currentGroup, true, dockMouse);
                                    else if (action === "focus") {
                                        const window = root.preferredWindow(dockButton.currentGroup);
                                        if (window) {
                                            window.minimized = false;
                                            window.activate();
                                        } else
                                            root.launch(dockButton.currentGroup, false, dockMouse);
                                    } else
                                        root.toggleGroup(dockButton.currentGroup, dockMouse);
                                } else if (mouse.button === Qt.MiddleButton) {
                                    const action = root.preferences.dockMiddleClick || "launch";
                                    if (action === "launch")
                                        root.launch(dockButton.currentGroup, true, dockMouse);
                                    else if (action === "close")
                                        for (const window of dockButton.currentGroup.windows)
                                            window.close();
                                } else if (mouse.button === Qt.RightButton) {
                                    if (dockButton.menuOpen || menuPrepare.running) {
                                        menuPrepare.stop();
                                        dockButton.menuOpen = false;
                                    } else {
                                        const menu = dockButton.ensureMenu();
                                        if (menu) {
                                            menu.prepareCards();
                                            menuPrepare.restart();
                                        }
                                    }
                                }
                            }
                            onWheel: function (wheel) {
                                const delta = wheel.pixelDelta.y || wheel.angleDelta.y || wheel.pixelDelta.x || wheel.angleDelta.x;
                                if (!delta)
                                    return;
                                if (root.scrollDock(delta)) {
                                    wheel.accepted = true;
                                    return;
                                }
                                if (root.preferences.dockScroll === "none") {
                                    wheel.accepted = false;
                                    return;
                                }
                                const now = Date.now();
                                if (now - lastScroll < 140)
                                    return;
                                lastScroll = now;
                                root.cycleGroup(dockButton.currentGroup, delta * (root.preferences.dockScrollDirection === "reverse" ? -1 : 1));
                            }
                        }

                        // Let card creation, text layout and the parent layout settle
                        // while the surface is hidden, before starting its reveal.
                        Timer {
                            id: menuPrepare
                            interval: 32
                            onTriggered: if (!dockButton.exiting && !root.draggedId) {
                                if (dockButton.appMenu)
                                    dockButton.appMenu.layoutCards();
                                dockButton.menuOpen = true;
                            }
                        }
                    }
                }
                GridLayout {
                    id: dockWidgets
                    // Keep a populated section visible while its first child is laid out.
                    // Hiding it from its own zero implicit width prevents that first layout.
                    visible: (root.preferences.layout?.dock.length || 0) > 0
                    rows: 1
                    columnSpacing: Theme.barControlGap
                    Layout.alignment: Qt.AlignVCenter
                }
            }
        }
    }

    Connections {
        function onObjectInsertedPost(object, index) {
            root.associatePendingLaunchToplevel(object);
            root.refreshAppGroups();
        }

        function onObjectRemovedPost(object, index) {
            root.windowFocusHistory = root.windowFocusHistory.filter(window => window && window !== object);
            root.minimisedWindowHistory = root.minimisedWindowHistory.filter(window => window && window !== object);
            const remainingTargets = Object.assign({}, root.groupRestoreTargets);
            for (const id of Object.keys(remainingTargets)) {
                if (!remainingTargets[id] || remainingTargets[id] === object)
                    delete remainingTargets[id];
            }
            root.groupRestoreTargets = remainingTargets;
            root.removeToplevelAssociation(object);
            if (root.pendingLaunchToplevel === object) {
                root.pendingLaunchToplevel = null;
                root.pendingLaunchGroupId = "";
                pendingLaunchTimer.stop();
            }
            root.refreshAppGroups();
        }

        target: ToplevelManager.toplevels
    }

    Connections {
        function onApplicationsChanged() {
            root.desktopEntryCache = new Map();
            root.steamDesktopEntryCache = new Map();
            if (!steamGameCatalog.running)
                steamGameCatalog.running = true;
            root.refreshAppGroups();
        }

        target: DesktopEntries
    }
}
