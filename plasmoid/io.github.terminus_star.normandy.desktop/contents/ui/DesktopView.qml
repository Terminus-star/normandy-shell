/*
    SPDX-FileCopyrightText: 2014-2015 Eike Hein <hein@kde.org>
    SPDX-FileCopyrightText: 2023 Harald Sitter <sitter@kde.org>

    SPDX-License-Identifier: GPL-2.0-or-later
*/
// Normandy Desktop: copy of FolderView.qml for the desktop root view, with free icon placement.
// The GridView is replaced by a Flickable (id gridView, same name and same members the rest of the code
// uses) that holds a Repeater; every icon sits at its own x/y (see code/FreePlacement.js). Folder popups
// keep using FolderView.qml with the real GridView.
pragma ComponentBehavior: Bound

import QtQuick
import QtQml

import org.kde.plasma.plasmoid
import org.kde.kirigami as Kirigami
import org.kde.plasma.components as PlasmaComponents
import org.kde.kquickcontrolsaddons

import org.kde.private.desktopcontainment.folder as Folder
import "code/FolderTools.js" as FolderTools
import "code/FreePlacement.js" as FreePlacement

FocusScope {
    id: main

    signal pressed()

    property Folder.FolderModel model: dir
    property Item rubberBand: null

    property alias view: gridView
    property alias isRootView: gridView.isRootView
    property alias currentIndex: gridView.currentIndex
    property alias url: dir.url
    property alias status: dir.status
    property alias perStripe: positioner.perStripe
    property alias positionerApplet: positioner.applet
    property alias errorString: dir.errorString
    property alias dragging: dir.dragging
    property alias dragInProgressAnywhere: dir.dragInProgressAnywhere
    property alias locked: dir.locked
    property alias sortMode: dir.sortMode
    property alias filterMode: dir.filterMode
    property alias filterPattern: dir.filterPattern
    property alias filterMimeTypes: dir.filterMimeTypes
    property alias showHiddenFiles: dir.showHiddenFiles
    property alias creatingNewItems: dir.creatingNewItems
    property alias flow: gridView.flow
    property alias layoutDirection: gridView.layoutDirection
    property alias cellWidth: gridView.cellWidth
    property alias cellHeight: gridView.cellHeight
    property alias overflowing: gridView.overflowing
    property alias scrollLeft: gridView.scrollLeft
    property alias scrollRight: gridView.scrollRight
    property alias scrollUp: gridView.scrollUp
    property alias scrollDown: gridView.scrollDown
    property alias hoveredItem: gridView.hoveredItem
    property alias containsMouse: listener.containsMouse
    property var history: []
    property var lastPosition: null
    property bool goingBack: false
    readonly property bool krunnerAvailable: Folder.KRunnerChecker.krunnerAvailable
    readonly property BackButtonItem backButton: backButtonLoader.item as BackButtonItem
    property var dialog: null
    property RenameEditor editor: null
    property string searchString: ""

    function positionViewAtBeginning() {
        gridView.positionViewAtBeginning();
    }

    function rename() {
        if (gridView.currentIndex !== -1) {
            let renameAction = model.action("rename");
            if (renameAction && !renameAction.enabled) {
                return;
            }

            if (!main.editor) {
                editor = editorComponent.createObject(listener);
            }

            main.editor.targetItem = gridView.currentItem;
        }
    }

    function cancelRename() {
        if (main.editor) {
            main.editor.targetItem = null;
        }
    }

    function linkHere(sourceUrl) {
        dir.linkHere(sourceUrl);
    }

    function handleDragMove(x, y) {
        let pos = mapToItem(gridView.contentItem, x, y);
        let item = gridView.safeItemAt(pos.x, pos.y);

        if (item && item.isDir) {
            hoveredItem = item;
        } else {
            hoveredItem = null;
        }
    }

    function endDragMove() {
        if (hoveredItem && !hoveredItem.popupDialog) {
            hoveredItem = null;
        }
    }

    function dropItemAt(pos) {
        let item = gridView.safeItemAt(pos.x, pos.y);

        if (item && !item.blank) {
            gridView.currentIndex = item.index
            return positioner.map(item.index);
        }

        return -1;
    }

    function drop(target, event, pos) {
        let dropPos = mapToItem(gridView.contentItem, pos.x, pos.y);
        dir.drop(target, event, dropItemAt(dropPos), Plasmoid.isContainment && !Plasmoid.immutable);
    }

    function generateDragImage() {
        for (let i = 0; i < gridView.count; i++) {
            let item = gridView.itemAtIndex(i) as FolderItemDelegate;
            if (item) {
                item.updateDragImage();
            }
        }
    }

    Connections {
        target: root
        function onExpandedChanged() {
            if (root.expanded && dir.status === Folder.FolderModel.Ready && !gridView.model) {
                gridView.model = positioner;
            }
        }
    }

    Binding {
        target: Plasmoid
        property: "busy"
        value: !gridView.model && dir.status === Folder.FolderModel.Listing
        restoreMode: Binding.RestoreBinding
    }

    function doCd(row) {
        history.push({ url: url, index: gridView.currentIndex, yPosition: gridView.visibleArea.yPosition});
        historyChanged();
        dir.cd(row);
        gridView.currentIndex = -1;
    }

    function doBack() : bool {
        if (!root.useListViewMode || history.length < 1) {
            return false
        }
        goingBack = true;
        gridView.currentIndex = -1;
        lastPosition = history.pop();
        url = lastPosition.url;
        historyChanged();
        return true
    }

    Loader {
        id: backButtonLoader
        active: root.useListViewMode
        sourceComponent: BackButtonItem {
            width: gridView.cellWidth
            height: gridView.cellHeight
            visible: main.history.length !== 0
            iconSize: gridView.iconSize

            onBackRequested: main.doBack()
            onContainsMouseChanged: {
                if (containsMouse) {
                    gridView.hoveredItem = null;
                }
            }
        }
    }

    Folder.EventGenerator {
        id: eventGenerator
    }

    MouseEventListener {
        id: listener

        enabled: !Plasmoid.containment.corona.editMode

        anchors {
            topMargin: main.backButton?.visible ? main.backButton.height : undefined
            fill: parent
        }

        property alias hoveredItem: gridView.hoveredItem

        property FolderItemDelegate pressedItem: null
        property int pressX: -1
        property int pressY: -1
        property var cPress: null
        property bool doubleClickInProgress: false
        property bool itemWasSingleSelectionWhenPressed: false
        property bool renameByLabelClickInitiated: false

        acceptedButtons: root.inPanel
            ? (Qt.LeftButton | Qt.MiddleButton | Qt.RightButton | Qt.BackButton)
            : (Qt.LeftButton | Qt.RightButton)

        hoverEnabled: true

        onPressXChanged: {
            cPress = mapToItem(gridView.contentItem, pressX, pressY);
        }

        onPressYChanged: {
            cPress = mapToItem(gridView.contentItem, pressX, pressY);
        }

        onPressed: mouse => {

            // Ignore press events outside the viewport (i.e. on scrollbars).
            if (!scrollArea.viewport.contains(Qt.point(mouse.x, mouse.y))) {
                return;
            }

            // Ignore clicks if main.editor is enabled and we click on that
            // BUG:494558
            if (main.editor && childAt(mouse.x, mouse.y) === main.editor) {
                return;
            }

            scrollArea.focus = true;

            if (mouse.buttons & Qt.BackButton) {
                mouse.accepted = main.doBack();
                return;
            }

            if (main.editor && childAt(mouse.x, mouse.y) !== main.editor) {
                main.editor.commit();
            }

            const mappedPos = mapToItem(gridView.contentItem, mouse.x, mouse.y)
            const index = gridView.safeIndexAt(mappedPos.x, mappedPos.y);
            const indexItem = gridView.itemAtIndex(index) as FolderItemDelegate;

            if (indexItem && indexItem.iconArea) { // update position in case of touch or untriggered hover
                gridView.currentIndex = index;
                hoveredItem = indexItem;
            } else {
                gridView.currentIndex = -1
                hoveredItem = null;
            }

            if (mouse.source === Qt.MouseEventSynthesizedByQt) {
                gridView.hoveredItem?.hideToolTip();
            }

            pressX = mouse.x;
            pressY = mouse.y;

            if (!hoveredItem || hoveredItem.blank) {
                if (!gridView.ctrlPressed) {
                    gridView.currentIndex = -1;
                    dir.clearSelection();
                }

                if (mouse.buttons & Qt.RightButton) {
                    clearPressState();

                    // If it's the desktop, fall through to the desktop context menu plugin
                    // Disallow opening contextmenu if we're already creating new items
                    if (!dir.usedByContainment && !dir.creatingNewItems) {
                        dir.openContextMenu(main, mouse.modifiers);
                        mouse.accepted = true;
                    }
                }
            } else {
                pressedItem = hoveredItem;
                itemWasSingleSelectionWhenPressed = hoveredItem.selected && dir.selectionCount === 1;

                let pos = mapToItem(hoveredItem.actionsOverlay, mouse.x, mouse.y);

                if (!(pos.x <= hoveredItem.actionsOverlay.width && pos.y <= hoveredItem.actionsOverlay.height)) {
                    if (gridView.shiftPressed && gridView.currentIndex !== -1) {
                        positioner.setRangeSelected(gridView.anchorIndex, hoveredItem.index);
                    } else {
                        // Deselecting everything else when one item is clicked is handled in onReleased in order to distinguish between drag and click
                        if (!gridView.ctrlPressed && !dir.isSelected(positioner.map(hoveredItem.index))) {
                            dir.clearSelection();
                        }

                        if (gridView.ctrlPressed) {
                            dir.toggleSelected(positioner.map(hoveredItem.index));
                        } else {
                            dir.setSelected(positioner.map(hoveredItem.index));
                        }
                    }

                    gridView.currentIndex = hoveredItem.index;

                    if (mouse.buttons & Qt.RightButton) {
                        pressedItem.hideToolTip();

                        clearPressState();

                        dir.openContextMenu(hoveredItem, mouse.modifiers);
                        mouse.accepted = true;
                    }
                }
            }

            main.pressed();
        }

        onCanceled: pressCanceled()

        onReleased: mouse => {
            // if we click on an item, cancel the current selection and select just the clicked icon
            // the cachedRectangleSelection guards this release being associated with an existing drag
            if (!gridView.cachedRectangleSelection && hoveredItem && !hoveredItem.blank && mouse.button !== Qt.RightButton) {
                const pos = mapToItem(hoveredItem.actionsOverlay, mouse.x, mouse.y);
                if (!(pos.x <= hoveredItem.actionsOverlay.width && pos.y <= hoveredItem.actionsOverlay.height)
                    && (!(gridView.shiftPressed && gridView.currentIndex !== -1) && !gridView.ctrlPressed)) {
                        dir.clearSelection();
                        dir.setSelected(positioner.map(hoveredItem.index));
                }
            }
            pressCanceled();
        }

        onPressAndHold: mouse => {
            if (mouse.source === Qt.MouseEventSynthesizedByQt) {
                pressedItem?.hideToolTip();
                clearPressState();
                if (hoveredItem) {
                    dir.openContextMenu(hoveredItem, mouse.modifiers);
                }
            }
        }

        onClicked: mouse => {
            clearPressState();

            if (mouse.button === Qt.RightButton ||
                (main.editor && childAt(mouse.x, mouse.y) === main.editor)) {
                return;
            }

            if (!hoveredItem || hoveredItem.blank || gridView.currentIndex === -1 || gridView.ctrlPressed || gridView.shiftPressed) {
                // Bug 357367: Replay mouse event, so containment actions assigned to left mouse button work.
                eventGenerator.sendMouseEvent(root, Folder.EventGenerator.MouseButtonPress, mouse.x, mouse.y, mouse.button, mouse.buttons, mouse.modifiers);
                return;
            }

            let pos = mapToItem(hoveredItem, mouse.x, mouse.y);

            // Moving from an item to its preview popup dialog doesn't unset hoveredItem
            // even though the cursor has left it, so we need to check whether the click
            // actually occurred inside the item we expect it in before going ahead. If it
            // didn't, clean up (e.g. dismissing the dialog as a side-effect of unsetting
            // hoveredItem) and abort.
            if (pos.x < 0 || pos.x > hoveredItem.width || pos.y < 0 || pos.y > hoveredItem.height) {
                hoveredItem = null;
                dir.clearSelection();

                return;
            // If the hoveredItem is clicked while having a preview popup dialog open,
            // only dismiss the dialog and abort.
            } else if (hoveredItem.popupDialog) {
                hoveredItem.closePopup();

                return;
            }

            pos = mapToItem(hoveredItem.actionsOverlay, mouse.x, mouse.y);

            if (!(pos.x <= hoveredItem.actionsOverlay.width && pos.y <= hoveredItem.actionsOverlay.height)) {

                // Clicked on the label of an already-selected item: schedule it for renaming when doubleClickTimer expires
                renameByLabelClickInitiated = (pos.x > hoveredItem.labelArea.x
                    && pos.x <= hoveredItem.labelArea.x + hoveredItem.labelArea.width
                    && pos.y > hoveredItem.labelArea.y
                    && pos.y <= hoveredItem.labelArea.y + hoveredItem.labelArea.height
                    && itemWasSingleSelectionWhenPressed
                    && gridView.currentIndex !== -1
                    && !Application.styleHints.singleClickActivation
                    && Plasmoid.configuration.renameInline
                )

                // Single-click mode and single-clicked on the item or
                // double-click mode and double-clicked on the item: activate it
                if (Application.styleHints.singleClickActivation || doubleClickInProgress || mouse.source === Qt.MouseEventSynthesizedByQt) {
                    doubleClickInProgress = false
                    if (mouse.modifiers & Qt.AltModifier) {
                        dir.openPropertiesDialog();
                    } else if (root.useListViewMode && mouse.button === Qt.LeftButton && hoveredItem.isDir) {
                        main.doCd(positioner.map(gridView.currentIndex));
                    } else {
                        dir.run(positioner.map(gridView.currentIndex));
                    }
                    hoveredItem = null;
                } else {
                    // None of the above: select it
                    doubleClickInProgress = true;
                    doubleClickTimer.start();
                }
            }
        }

        onPositionChanged: mouse => {
            gridView.ctrlPressed = (mouse.modifiers & Qt.ControlModifier);
            gridView.shiftPressed = (mouse.modifiers & Qt.ShiftModifier);

            const mappedPos = mapToItem(gridView.contentItem, mouse.x, mouse.y)
            const item = gridView.safeItemAt(mappedPos.x, mappedPos.y);
            const leftEdge = Math.min(gridView.contentX, gridView.originX);

            if (!item || item.blank) {
                if (gridView.hoveredItem && !root.containsDrag && (!main.dialog || !main.dialog.containsDrag) && !gridView.hoveredItem.popupDialog) {
                    gridView.hoveredItem = null;
                }
            }

            // Trigger autoscroll.
            if (pressX !== -1) {
                gridView.scrollLeft = (mouse.x <= 0 && gridView.contentX > leftEdge);
                gridView.scrollRight = (mouse.x >= gridView.width
                    && gridView.contentX < gridView.contentItem.width - gridView.width);
                gridView.scrollUp = (mouse.y <= 0 && gridView.contentY > 0);
                gridView.scrollDown = (mouse.y >= gridView.height
                    && gridView.contentY < gridView.contentItem.height - gridView.height);
            }

            // Update rubberband geometry.
            if (main.rubberBand) {
                if (!mouse.buttons & Qt.LeftButton) {
                    pressCanceled()
                    return;
                }

                let rB = main.rubberBand;
                let cPos = mapToItem(gridView.contentItem, mouse.x, mouse.y);

                if (cPos.x < cPress.x) {
                    rB.x = Math.max(leftEdge, cPos.x);
                    rB.width = Math.abs(rB.x - cPress.x);
                } else {
                    rB.x = cPress.x;
                    let ceil = Math.max(gridView.width, gridView.contentItem.width) + leftEdge;
                    rB.width = Math.min(ceil - rB.x, Math.abs(rB.x - cPos.x));
                }

                if (cPos.y < cPress.y) {
                    rB.y = Math.max(0, cPos.y);
                    rB.height = Math.abs(rB.y - cPress.y);
                } else {
                    rB.y = cPress.y;
                    let ceil = Math.max(gridView.height, gridView.contentItem.height);
                    rB.height = Math.min(ceil - rB.y, Math.abs(rB.y - cPos.y));
                }

                // Ensure rubberband is at least 1px in size or else it will become
                // invisible and not match any items.
                rB.width = Math.max(1, rB.width);
                rB.height = Math.max(1, rB.height);

                Qt.callLater(gridView.rectangleSelect, rB.x, rB.y, rB.width, rB.height, main.rubberBand);

                return;
            }

            // Drag initiation.
            if (pressX !== -1 && root.isDrag(pressX, pressY, mouse.x, mouse.y)) {
                if (pressedItem !== null && dir.isSelected(positioner.map(pressedItem.index))) {
                    if (pressedItem.dragImageBeingGenerated) {
                        return; // this should be very fast, we can try again next pixel
                    }
                    pressedItem.hideToolTip();
                    gridView.verticalDropHitscanOffset = pressedItem.iconArea.y + (pressedItem.iconArea.height / 2);
                    dir.dragSelected(mouse.x, mouse.y);
                    clearPressState();
                } else {
                    // Disable rubberband in popup list view mode or while renaming
                    if (root.useListViewMode || (main.editor && main.editor.targetItem) || (verticalScrollBar.active || horizontalScrollBar.active)) {
                        return;
                    }

                    dir.pinSelection();
                    main.rubberBand = rubberBandObject.createObject(gridView.contentItem, {x: cPress.x, y: cPress.y});
                    gridView.interactive = false;
                }
            }
        }

        Component {
            id: rubberBandObject

            Rectangle {
                id: rubberBand

                width: 0
                height: 0
                z: 99999

                SystemPalette {
                    id: sysPalette
                    colorGroup: SystemPalette.Active
                }

                radius: Kirigami.Units.cornerRadius
                border.color: sysPalette.highlight
                color: Qt.alpha(border.color, 0.3)

                function intersects(rect) {
                    return x + width >= rect.x && y + height >= rect.y && rect.x + rect.width >= x && rect.y + rect.height >= y;
                }

                function close() {
                    opacityAnimation.restart();
                }

                OpacityAnimator {
                    id: opacityAnimation
                    target: rubberBand
                    to: 0
                    from: 1
                    duration: Kirigami.Units.shortDuration

                    // This easing curve has an elognated start, which works
                    // better than a standard easing curve for the rubberband
                    // animation, which fades out fast and is generally of a
                    // small area.
                    easing {
                        bezierCurve: [0.4, 0.0, 1, 1]
                        type: Easing.Bezier
                    }

                    onFinished: {
                        rubberBand.visible = false;
                        rubberBand.enabled = false;
                        // We need to explicitly generate an image here
                        // to make sure we have one before we start dragging
                        main.generateDragImage();
                        rubberBand.destroy();
                    }
                }
            }
        }

        onContainsMouseChanged: {
            if (!containsMouse && !main.rubberBand) {
                clearPressState();
                if (!(hoveredItem?.popupDialog?.visible ?? false)) {
                    hoveredItem = null;
                }
            }
        }

        onHoveredItemChanged: {
            doubleClickInProgress = false;

            if (!hoveredItem) {
                hoverActivateTimer.stop();
            }
        }

        function pressCanceled() {
            if (main.rubberBand) {
                main.rubberBand.close();
                main.rubberBand = null;

                gridView.interactive = true;
                gridView.cachedRectangleSelection = null;
                dir.unpinSelection();
            }

            clearPressState();
            gridView.cancelAutoscroll();
        }

        function clearPressState() {
            pressedItem = null;
            pressX = -1;
            pressY = -1;
        }

        Timer {
            id: doubleClickTimer

            interval: Application.styleHints.mouseDoubleClickInterval
            onTriggered: {
                if (listener.renameByLabelClickInitiated && listener.doubleClickInProgress) {
                    main.rename()
                }
                listener.renameByLabelClickInitiated = false
                listener.doubleClickInProgress = false;
            }
        }

        Timer {
            id: hoverActivateTimer

            interval: root.hoverActivateDelay

            onTriggered: {
                if (!main.hoveredItem) {
                    return;
                }

                if (root.useListViewMode && main.dragging) {
                    main.doCd((main.hoveredItem as FolderItemDelegate).index);
                } else if (!root.useListViewMode && Plasmoid.configuration.popups) {
                    hoveredItem.openPopup();
                }
            }
        }

        FocusScope {
            id: scrollArea

            anchors.fill: parent

            focus: true

            property bool ready: false
            readonly property int viewportWidth: scrollArea.ready && viewport ? Math.ceil(viewport.width) : 0
            readonly property int viewportHeight: scrollArea.ready && viewport ? Math.ceil(viewport.height) : 0
            readonly property Flickable viewport: gridView

            Component.onCompleted: {
                scrollArea.ready = true;
            }

            Flickable {
                id: gridView
                clip: true
                anchors.fill: parent

                // ---- GridView look-alike: the members the rest of this file (and the delegate) use ----
                property var model: null
                readonly property int count: repeater.count
                property int currentIndex: -1
                readonly property Item currentItem: {
                    repeater.count; // re-evaluate when delegates are created or removed
                    return itemAtIndex(currentIndex);
                }
                // GridView.FlowLeftToRight / FlowTopToBottom (set by FolderViewLayer from "arrangement")
                property int flow: GridView.FlowLeftToRight
                property int layoutDirection: Qt.LeftToRight
                readonly property int effectiveLayoutDirection: layoutDirection

                function itemAtIndex(index) {
                    return index >= 0 ? repeater.itemAt(index) : null;
                }

                function positionViewAtBeginning() {
                    contentX = 0;
                    contentY = 0;
                }

                // Scrolls the minimum needed to show the item (GridView.Contain).
                function positionViewAtIndex(index, mode) {
                    const item = itemAtIndex(index);
                    if (!item) {
                        return;
                    }
                    if (item.y < contentY) {
                        contentY = item.y;
                    } else if (item.y + item.height > contentY + height) {
                        contentY = item.y + item.height - height;
                    }
                    if (item.x < contentX) {
                        contentX = item.x;
                    } else if (item.x + item.width > contentX + width) {
                        contentX = item.x + item.width - width;
                    }
                }

                // ---- free placement ----
                // freePositions config: { "<WxH>": { "<item name>": [x, y] } }, see code/FreePlacement.js
                property var storedAll: ({})
                // name -> [x, y] of the icons as shown now
                property var placement: ({})
                // true while placement is a plain flow layout (auto-arrange), nothing stored
                property bool shownSorted: false
                property string lastWritten: ""
                readonly property string resolution: FreePlacement.resolutionKey(width, height)

                function layoutOptions() {
                    return {
                        cellW: cellWidth,
                        cellH: cellHeight,
                        viewW: width,
                        viewH: height,
                        rows: flow === GridView.FlowLeftToRight,
                        rtl: layoutDirection === Qt.RightToLeft
                    };
                }

                function keyAt(row) {
                    return positioner.data(positioner.index(row, 0), Qt.DisplayRole);
                }

                function isPlaced(key) {
                    return placement[key] !== undefined;
                }

                function saveStored() {
                    lastWritten = JSON.stringify(storedAll);
                    Plasmoid.configuration.freePositions = lastWritten;
                }

                function relayout() {
                    layoutTimer.restart();
                }

                function doLayout() {
                    if (!model || !(width > 0) || !(height > 0)) {
                        return;
                    }
                    const items = [];
                    const rowCount = positioner.rowCount();
                    for (let i = 0; i < rowCount; i++) {
                        items.push({ key: keyAt(i) });
                    }
                    const manual = (main.sortMode === -1);
                    const res = resolution;
                    const stored = manual ? (storedAll[res] || {}) : {};
                    const result = FreePlacement.place(items, stored, layoutOptions());

                    // New files stay where they were first put, even if icons around them move later.
                    if (manual && result.fresh.length > 0) {
                        const all = storedAll;
                        all[res] = all[res] || {};
                        for (const key of result.fresh) {
                            all[res][key] = result.pos[key];
                        }
                        storedAll = all;
                        saveStored();
                    }

                    shownSorted = !manual;
                    placement = result.pos;

                    let right = 0;
                    let bottom = 0;
                    for (const key in result.pos) {
                        right = Math.max(right, result.pos[key][0] + cellWidth);
                        bottom = Math.max(bottom, result.pos[key][1] + cellHeight);
                    }
                    contentWidth = Math.max(width, right);
                    contentHeight = Math.max(height, bottom);
                }

                // Delegate rectangles (null for rows without a delegate yet), in content coordinates.
                function itemRects() {
                    const rects = [];
                    for (let i = 0; i < count; i++) {
                        const item = itemAtIndex(i);
                        rects.push(item && item.visible ? { x: item.x, y: item.y, w: item.width, h: item.height } : null);
                    }
                    return rects;
                }

                // Drop of icons that were dragged inside this view. dropPos: cursor in content coordinates.
                function moveItems(dropPos, urls) {
                    const entries = [];
                    let firstRow = -1;
                    // An icon drag always carries the selection (dir.dragSelected), so the moved icons are the selected rows.
                    // Matching `urls` by name would miss .desktop files, whose shown name is their Name= and not the file name.
                    for (let row = 0; row < count; row++) {
                        if (!dir.isSelected(positioner.map(row))) {
                            continue;
                        }
                        const offset = dir.dragCursorOffset(positioner.map(row));
                        if (offset.x === -1) {
                            continue;
                        }
                        if (firstRow === -1) {
                            firstRow = row;
                        }
                        entries.push({ key: keyAt(row), offX: offset.x, offY: offset.y });
                    }
                    if (entries.length === 0) {
                        return;
                    }

                    const o = layoutOptions();
                    o.viewW = Math.max(width, contentWidth);
                    o.viewH = Math.max(height, contentHeight);
                    const moved = FreePlacement.placeMoved(entries, dropPos, o);

                    const all = storedAll;
                    const res = resolution;
                    if (shownSorted) {
                        // Leaving auto-arrange: every icon keeps the place it has on screen now.
                        all[res] = {};
                        for (const key in placement) {
                            all[res][key] = placement[key];
                        }
                    }
                    all[res] = all[res] || {};
                    const shown = Object.assign({}, placement);
                    for (const key in moved) {
                        all[res][key] = moved[key];
                        shown[key] = moved[key];
                    }
                    storedAll = all;
                    saveStored();
                    shownSorted = false;
                    placement = shown;
                    if (main.sortMode !== -1) {
                        // Same as Plasma: dropping an icon switches auto-arrange off.
                        main.sortMode = -1;
                    }
                    currentIndex = firstRow;
                    relayout();
                }

                function renameStored(oldName, newName) {
                    storedAll = FreePlacement.renameKey(storedAll, oldName, newName);
                    saveStored();
                    relayout();
                }

                Timer {
                    id: layoutTimer
                    interval: 50 // lets size and model changes settle before icons are placed
                    onTriggered: gridView.doLayout()
                }

                onWidthChanged: relayout()
                onHeightChanged: relayout()
                onModelChanged: relayout()
                onFlowChanged: relayout()
                onLayoutDirectionChanged: relayout()
                onCellWidthChanged: relayout()
                onCellHeightChanged: relayout()

                Component.onCompleted: {
                    storedAll = FreePlacement.parsePositions(Plasmoid.configuration.freePositions);
                    lastWritten = Plasmoid.configuration.freePositions;
                }

                Connections {
                    target: Plasmoid.configuration

                    // Someone else (not this view) changed the stored positions, e.g. a config reload.
                    function onFreePositionsChanged() {
                        if (Plasmoid.configuration.freePositions !== gridView.lastWritten) {
                            gridView.storedAll = FreePlacement.parsePositions(Plasmoid.configuration.freePositions);
                            gridView.lastWritten = Plasmoid.configuration.freePositions;
                            gridView.relayout();
                        }
                    }
                }

                Connections {
                    target: main

                    function onSortModeChanged() {
                        gridView.relayout();
                    }
                }

                Connections {
                    target: positioner

                    function onRowsInserted() { gridView.relayout(); }
                    function onRowsRemoved() { gridView.relayout(); }
                    function onRowsMoved() { gridView.relayout(); }
                    function onModelReset() { gridView.relayout(); }
                    function onLayoutChanged() { gridView.relayout(); }
                }

                Repeater {
                    id: repeater

                    model: gridView.model

                    delegate: FolderItemDelegate {
                        view: gridView
                        x: gridView.placement[display] ? gridView.placement[display][0] : 0
                        y: gridView.placement[display] ? gridView.placement[display][1] : 0
                        // hidden until placed, so new icons do not flash at 0,0
                        visible: gridView.isPlaced(display)
                        width: gridView.cellWidth
                        height: contentHeight ? Math.min(contentHeight, gridView.cellHeight) : gridView.cellHeight
                        isOnRootView: main.isRootView
                    }
                }

                property bool isRootView: false

                readonly property int iconSize: root.useListViewMode
                    ? Kirigami.Units.iconSizes.small
                    : FolderTools.iconSizeFromTheme(Plasmoid.configuration.iconSize)
                property int verticalDropHitscanOffset: 0

                property FolderItemDelegate hoveredItem: null

                property int anchorIndex: 0
                property bool ctrlPressed: false
                property bool shiftPressed: false

                property bool overflowing: {
                    // widthRatio or heightRatio may be 0 when it's not actually
                    // overflowing, so account for that.
                    let widthOverflow =  visibleArea.widthRatio > 0.0 && visibleArea.widthRatio < 1.0
                    let heightOverflow = visibleArea.heightRatio > 0.0 && visibleArea.heightRatio < 1.0
                    return widthOverflow || heightOverflow
                }

                property bool scrollLeft: false
                property bool scrollRight: false
                property bool scrollUp: false
                property bool scrollDown: false

                property var cachedRectangleSelection: null

                boundsBehavior: Flickable.StopAtBounds
                focus: true

                // The delegate under (x, y) (content coordinates), topmost first; no grid cell lookup.
                function safeItemAt(x, y) {
                    for (let i = count - 1; i >= 0; i--) {
                        const item = itemAtIndex(i);
                        if (item && item.visible && x >= item.x && y >= item.y
                            && x < item.x + item.width && y < item.y + item.height) {
                            return item;
                        }
                    }
                    return undefined;
                }

                function safeIndexAt(x, y) {
                    const item = safeItemAt(x, y);
                    return item ? item.index : -1;
                }

                PlasmaComponents.ScrollBar.vertical: PlasmaComponents.ScrollBar {
                    id: verticalScrollBar
                }
                PlasmaComponents.ScrollBar.horizontal: PlasmaComponents.ScrollBar {
                    id: horizontalScrollBar
                }

                function calcExtraSpacing(cellSize, containerSize) {
                    const availableColumns = Math.floor(containerSize / cellSize);
                    let extraSpacing = 0;
                    if (availableColumns > 0) {
                        let allColumnSize = availableColumns * cellSize;
                        let extraSpace = Math.max(containerSize - allColumnSize, 0);
                        extraSpacing = extraSpace / availableColumns;
                    }
                    return Math.floor(extraSpacing);
                }

                property real cellWidth: {
                    if (root.useListViewMode) {
                        return gridView.width - (verticalScrollBar.visible ? verticalScrollBar.width : 0);
                    } else {
                        const iconWidth = iconSize + (2 * Kirigami.Units.gridUnit) + (2 * Kirigami.Units.smallSpacing);
                        if (root.isContainment && isRootView && scrollArea.viewportWidth > 0) {
                            const minIconWidth = Math.max(iconWidth, Kirigami.Units.iconSizes.small * ((Plasmoid.configuration.labelWidth * 2) + 4));
                            const extraWidth = calcExtraSpacing(minIconWidth, scrollArea.viewportWidth);
                            return minIconWidth + extraWidth;
                        } else {
                            return iconWidth;
                        }
                    }
                }

                property real cellHeight: {
                    if (root.useListViewMode) {
                        return Math.ceil((Math.max(Kirigami.Units.iconSizes.sizeForLabels, iconSize)
                            + Math.max(highlightItemSvg.margins.top + highlightItemSvg.margins.bottom,
                            listItemSvg.margins.top + listItemSvg.margins.bottom)) / 2) * 2;
                    } else {
                        // the smallSpacings are for padding
                        const iconHeight = iconSize + (Kirigami.Units.gridUnit * Plasmoid.configuration.textLines) + (Kirigami.Units.smallSpacing * 3);
                        if (root.isContainment && isRootView && scrollArea.viewportHeight > 0) {
                            let extraHeight = calcExtraSpacing(iconHeight, scrollArea.viewportHeight);
                            return iconHeight + extraHeight;
                        } else {
                            return iconHeight;
                        }
                    }
                }

                onContentXChanged: {
                    if (hoveredItem) {
                        hoverActivateTimer.stop();
                    }

                    cancelRename();

                    dir.setDragHotSpotScrollOffset(contentX, contentY);

                    if (contentX === 0) {
                        scrollLeft = false;
                    }

                    if (contentX === contentItem.width - width) {
                        scrollRight = false;
                    }

                    // Update rubberband geometry.
                    if (main.rubberBand) {
                        const rB = main.rubberBand;

                        if (scrollLeft) {
                            rB.x = Math.min(gridView.contentX, gridView.originX);
                            rB.width = listener.cPress.x;
                        }

                        if (scrollRight) {
                            const lastCol = gridView.contentX + gridView.width;
                            rB.width = lastCol - rB.x;
                        }

                        Qt.callLater(gridView.rectangleSelect, rB.x, rB.y, rB.width, rB.height, main.rubberBand);
                    }
                }

                onContentYChanged: {
                    if (hoveredItem) {
                        hoverActivateTimer.stop();
                    }

                    main.cancelRename();

                    dir.setDragHotSpotScrollOffset(contentX, contentY);

                    if (contentY === 0) {
                        scrollUp = false;
                    }

                    if (contentY === contentItem.height - height) {
                        scrollDown = false;
                    }

                    // Update rubberband geometry.
                    if (main.rubberBand) {
                        const rB = main.rubberBand;

                        if (scrollUp) {
                            rB.y = 0;
                            rB.height = listener.cPress.y;
                        }

                        if (scrollDown) {
                            const lastRow = gridView.contentY + gridView.height;
                            rB.height = lastRow - rB.y;
                        }

                        Qt.callLater(gridView.rectangleSelect, rB.x, rB.y, rB.width, rB.height, main.rubberBand);
                    }
                }

                onScrollLeftChanged: {
                    if (scrollLeft && gridView.visibleArea.widthRatio < 1.0) {
                        smoothX.enabled = true;
                        contentX = (gridView.flow === GridView.FlowLeftToRight) ? gridView.contentX : gridView.originX;
                    } else {
                        contentX = contentX;
                        smoothX.enabled = false;
                    }
                }

                onScrollRightChanged: {
                    if (scrollRight && gridView.visibleArea.widthRatio < 1.0) {
                        smoothX.enabled = true;
                        contentX = ((gridView.flow === GridView.FlowLeftToRight) ? gridView.contentX : gridView.originX)
                            + (contentItem.width - width);
                    } else {
                        contentX = contentX;
                        smoothX.enabled = false;
                    }
                }

                onScrollUpChanged: {
                    if (scrollUp && gridView.visibleArea.heightRatio < 1.0) {
                        smoothY.enabled = true;
                        contentY = 0;
                    } else {
                        contentY = contentY;
                        smoothY.enabled = false;
                    }
                }

                onScrollDownChanged: {
                    if (scrollDown && gridView.visibleArea.heightRatio < 1.0) {
                        smoothY.enabled = true;
                        contentY = contentItem.height - height;
                    } else {
                        contentY = contentY;
                        smoothY.enabled = false;
                    }
                }

                onCurrentIndexChanged: {
                    positionViewAtIndex(currentIndex, GridView.Contain);
                }

                onCachedRectangleSelectionChanged: {
                    if (cachedRectangleSelection === null) {
                        return;
                    }

                    if (cachedRectangleSelection.length) {
                        // Set current index to start of selection.
                        // cachedRectangleSelection is pre-sorted.
                        currentIndex = cachedRectangleSelection[0];
                    }

                    dir.updateSelection(cachedRectangleSelection.map(row => positioner.map(row)),
                        gridView.ctrlPressed);
                }

                function updateSelection(modifier) {
                    if (modifier & Qt.ShiftModifier) {
                        positioner.setRangeSelected(anchorIndex, currentIndex);
                    } else {
                        dir.clearSelection();
                        dir.setSelected(positioner.map(currentIndex));
                    }
                }

                function cancelAutoscroll() {
                    scrollLeft = false;
                    scrollRight = false;
                    scrollUp = false;
                    scrollDown = false;
                }

                // Rubber band: select every icon whose rectangle touches the band (step 3 may refine this).
                function rectangleSelect(x, y, width, height, rubberBand) {
                    gridView.cachedRectangleSelection = FreePlacement.itemsInRect(itemRects(), { x: x, y: y, w: width, h: height });
                }

                function runOrCdSelected() {
                    if (currentIndex !== -1 && dir.hasSelection()) {
                        if (root.useListViewMode && currentItem.isDir) {
                            main.doCd(positioner.map(currentIndex));
                        } else {
                            dir.runSelected();
                        }
                    }
                }

                Behavior on contentX { id: smoothX; enabled: false; SmoothedAnimation { velocity: 700 } }
                Behavior on contentY { id: smoothY; enabled: false; SmoothedAnimation { velocity: 700 } }

                Keys.onReturnPressed: event => {
                    if (event.modifiers === Qt.AltModifier) {
                        dir.openPropertiesDialog();
                    } else {
                        runOrCdSelected();
                    }
                }

                Keys.onEnterPressed: event => Keys.returnPressed(event)

                Keys.onMenuPressed: event => {
                    if (currentIndex !== -1 && dir.hasSelection() && currentItem) {
                        dir.setSelected(positioner.map(currentIndex));
                        dir.openContextMenu(currentItem, event.modifiers, false);
                    } else {
                        // Otherwise let the containment handle it.
                        event.accepted = false;
                    }
                }

                Keys.onEscapePressed: event => {
                    if (!main.editor || !main.editor.targetItem) {
                        dir.clearSelection();
                        event.accepted = false;
                    }
                }

                Folder.ShortCut {
                    Component.onCompleted: {
                        installAsEventFilterFor(gridView);
                    }

                    onDeleteFile: {
                        dir.deleteSelected();
                    }

                    onRenameFile: {
                        main.rename();
                    }

                    onMoveToTrash: {
                        const action = dir.action("trash");
                        if (action && action.enabled) {
                            action.trigger();
                        }
                    }

                    onCreateFolder: {
                        dir.createFolder();
                    }
                }

                Timer {
                    id: typeAheadTimer
                    interval: 500 // Resets search string after 0.5 seconds of inactivity
                    onTriggered: main.searchString = ""
                }

                Keys.onPressed: event => {
                    // Start by assuming we might handle it
                    event.accepted = true;

                    if (event.key === Qt.Key_Control) {
                        ctrlPressed = true;
                    } else if (event.key === Qt.Key_Shift) {
                        shiftPressed = true;

                        if (currentIndex !== -1) {
                            anchorIndex = currentIndex;
                        }
                    } else if (event.key === Qt.Key_Home) {
                        currentIndex = 0;
                        updateSelection(event.modifiers);
                    } else if (event.key === Qt.Key_End) {
                        currentIndex = count - 1;
                        updateSelection(event.modifiers);
                    } else if (event.matches(StandardKey.Copy)) {
                        dir.copy();
                    } else if (event.matches(StandardKey.Paste)) {
                        dir.paste();
                    } else if (event.matches(StandardKey.Cut)) {
                        dir.cut();
                    } else if (event.matches(StandardKey.Undo)) {
                        dir.undo();
                    } else if (event.matches(StandardKey.Refresh)) {
                        dir.refresh();
                    } else if (event.matches(StandardKey.SelectAll)) {
                        positioner.setRangeSelected(0, count - 1);
                    } else if ( (root.inPanel || !main.krunnerAvailable || Plasmoid.configuration.useTypeAhead) && event.text.length === 1 && (event.modifiers === Qt.NoModifier || event.modifiers === Qt.ShiftModifier)) {
                        typeAheadTimer.restart();
                        const charPressed = event.text.toLowerCase();

                        if (main.searchString.length >= 1 && main.searchString.indexOf(charPressed) !== 0) {
                            main.searchString += charPressed;
                        } else if (main.searchString !== charPressed) {
                            main.searchString = charPressed;
                        }

                        let matches = [];
                        for (let i = 0; i < gridView.count; i++) {
                            const itemData = positioner.data(positioner.index(i, 0), Qt.DisplayRole);
                            if (itemData && itemData.toLowerCase().indexOf(main.searchString) === 0) {
                                matches.push(i);
                            }
                        }

                        if (matches.length > 0) {
                            let nextIdx = matches[0];
                            if (main.searchString.length === 1) {
                                for (let j = 0; j < matches.length; j++) {
                                    if (matches[j] > gridView.currentIndex) {
                                        nextIdx = matches[j];
                                        break;
                                    }
                                }
                            }
                            currentIndex = nextIdx;
                            dir.clearSelection();
                            dir.setSelected(positioner.map(nextIdx));
                        } else {
                            main.searchString = charPressed;
                        }
                    }
                    // Fallback for everything else (Escape, Enter, or if Type-Ahead is disabled)
                    else {
                        event.accepted = false;
                    }
                }

                Keys.onReleased: event => {
                    if (event.key === Qt.Key_Control) {
                        ctrlPressed = false;
                    } else if (event.key === Qt.Key_Shift) {
                        shiftPressed = false;
                        anchorIndex = 0;
                    }
                }


                // Arrow keys: nearest icon (by centre) in that direction on screen (step 3 may refine this).
                function navigate(direction, modifiers) {
                    const next = FreePlacement.nearestInDirection(itemRects(), currentIndex, direction);
                    if (next !== -1 && next !== currentIndex) {
                        currentIndex = next;
                        updateSelection(modifiers);
                    }
                }

                Keys.onLeftPressed: event => {
                    if (!main.doBack()) {
                        navigate("left", event.modifiers);
                    }
                }

                Keys.onRightPressed: event => {
                    if (root.useListViewMode) {
                        if (currentIndex !== -1 && dir.hasSelection() && currentItem.isDir) {
                            main.doCd(positioner.map(currentIndex));
                        }
                    } else {
                        navigate("right", event.modifiers);
                    }
                }

                Keys.onUpPressed: event => navigate("up", event.modifiers)

                Keys.onDownPressed: event => navigate("down", event.modifiers)

                Keys.onBackPressed: event => {
                    event.accepted = main.doBack();
                }

                Connections {
                    target: Plasmoid.configuration

                    function onUrlChanged() {
                        main.history = [];
                        main.historyChanged();
                    }
                }
            }

            Kirigami.InlineMessage {
                width: parent.width / 2.0
                anchors.horizontalCenter: parent.horizontalCenter
                type: Kirigami.MessageType.Warning
                text: i18nc("@info",
                    "There are a lot of files and folders on the desktop. This can cause bugs and performance issues. Please consider moving some of them elsewhere.")
                // Note: the trigger amount is intentionally lower than the screen mapping cap. We want to warn ahead of hitting our caps.
                visible: main.isRootView && gridView.count > 2048
            }
        }

        Folder.WheelInterceptor {
            anchors.fill: parent

            enabled: root.isContainment && !gridView.overflowing
            destination: root
        }

        Folder.FolderModel {
            id: dir

            usedByContainment: root.isContainment && main.isRootView
            sortDesc: Plasmoid.configuration.sortDesc
            sortDirsFirst: Plasmoid.configuration.sortDirsFirst
            parseDesktopFiles: (Plasmoid.configuration.url === "desktop:/")
            previews: Plasmoid.configuration.previews
            previewPlugins: Plasmoid.configuration.previewPlugins
            applet: Plasmoid

            onRequestRename: main.rename()

            onPopupMenuAboutToShow: (dropJob, mimeData, x, y) => {
                if (Plasmoid.isContainment && !Plasmoid.immutable) {
                    root.processMimeData(mimeData, x, y, dropJob);
                }
            }

            // Create drag images before dragging
            // Due to async operations we can't call this before dragging starts,
            // but we have to call it after a selection is done
            onSelectionDone: main.generateDragImage()

            onListingCompleted: {
                if (!gridView.model && root.expanded) {
                    gridView.model = positioner;
                    gridView.currentIndex = inPanel ? 0 : -1;
                } else if (main.goingBack) {
                    main.goingBack = false;
                    gridView.currentIndex = Math.min(main.lastPosition.index, gridView.count - 1);
                    setSelected(positioner.map(gridView.currentIndex));
                    gridView.contentY = main.lastPosition.yPosition * gridView.contentHeight;
                }
            }

            // Icons of this view were dropped on it: x, y = cursor in view coordinates.
            onMove: (x, y, urls) => {
                gridView.moveItems(gridView.mapToItem(gridView.contentItem, x, y), urls);
                main.generateDragImage(); // in case the user drags again
            }

            onItemRenamed: (filename, newFilename) => gridView.renameStored(filename, newFilename)
        }

        Folder.Positioner {
            id: positioner

            // Always off: the model passes straight through (no grid cells, no blank rows) and Plasma's own
            // "positions" config is never read or written.
            enabled: false

            folderModel: dir

            optimalStripes: Math.floor((gridView.flow === GridView.FlowLeftToRight)
                ? (gridView.height / gridView.cellHeight)
                : (gridView.width / gridView.cellWidth))
            perStripe: Math.floor((gridView.flow === GridView.FlowLeftToRight)
                ? (gridView.width / gridView.cellWidth)
                : (gridView.height / gridView.cellHeight))

            onModelReset: {
                // When reset, listener.pressedItem will be invalidated.
                listener.pressedItem = null;
            }
        }

        Folder.ItemViewAdapter {
            id: viewAdapter

            adapterView: gridView
            adapterModel: positioner
            adapterIconSize: gridView.iconSize * 2
            adapterVisibleArea: Qt.rect(gridView.contentX, gridView.contentY, gridView.contentWidth, gridView.contentHeight)

            Component.onCompleted: {
                gridView.movementStarted.connect(viewAdapter.viewScrolled);
                dir.viewAdapter = viewAdapter;
            }
        }

        Component {
            id: editorComponent

            RenameEditor {
                id: editor

                visible: false

                inPanel: root.inPanel
                useListViewMode: root.useListViewMode

                onCommit: {
                    if (targetItem) {
                        dir.rename(positioner.map(targetItem.index), text);
                        targetItem = null;
                        gridView.forceActiveFocus();
                    }
                }

                onVisibleChanged: {
                    if (root.visible) {
                        focus = true;
                    } else {
                        scrollArea.focus = true;
                    }
                }
            }
        }
    }
}
