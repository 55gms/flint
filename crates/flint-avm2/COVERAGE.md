# AVM2 coverage

The checklist of plan 4: every `flash.*` and top-level class the 15 AS3 games name (from `census/census.json`, plus the two SWFs Bloons TD 3 and Happy Wheels unpack at run time and the `resources.swf` Plants vs. Zombies downloads), each with the members whose names the games use. Member names are matched by name only, so a line may list a member a game uses on a class of its own. The number is how many games name the class. `display3D` (Stage3D) appears in none of them.

## Top level

- [x] `ArgumentError` (3): `length`
- [x] `Array` (15): `CASEINSENSITIVE`, `DESCENDING`, `RETURNINDEXEDARRAY`, `NUMERIC`, `concat`, `filter`, `indexOf`, `join`, `lastIndexOf`, `length`, `map`, `pop`, `push`, `reverse`, `shift`, `slice`, `sort`, `sortOn`, `splice`, `unshift`
- [x] `Boolean` (15): `toString`, `valueOf`, `length`
- [x] `Class` (15): `prototype`, `length`
- [x] `Date` (14): `length`, `parse`, `UTC`, `valueOf`, `toString`, `getDay`, `getTime`, `getFullYear`, `getMonth`, `getDate`, `getHours`, `getMinutes`, `getSeconds`, `getUTCFullYear`, `getUTCMonth`, `getUTCDate`, `getUTCHours`, `getUTCMinutes`, `getUTCSeconds`, `fullYear`, `month`, `date`, `minutes`, `seconds`, `time`, `day`
- [x] `Error` (15): `name`, `message`, `errorID`, `getStackTrace`, `length`
- [x] `Function` (15): `length`, `prototype`, `apply`, `call`
- [x] `JSON` (1): `parse`, `stringify`
- [x] `Math` (15): `PI`, `abs`, `acos`, `asin`, `atan`, `ceil`, `cos`, `exp`, `floor`, `log`, `round`, `sin`, `sqrt`, `tan`, `atan2`, `pow`, `max`, `min`, `random`
- [x] `Namespace` (4): `uri`, `toString`, `valueOf`, `length`
- [x] `Number` (15): `MAX_VALUE`, `MIN_VALUE`, `NaN`, `NEGATIVE_INFINITY`, `POSITIVE_INFINITY`, `PI`, `abs`, `acos`, `asin`, `atan`, `atan2`, `ceil`, `cos`, `exp`, `floor`, `log`, `max`, `min`, `pow`, `random`, `round`, `sin`, `sqrt`, `tan`, `toFixed`, `toString`, `valueOf`, `length`
- [x] `Object` (15): `hasOwnProperty`, `length`
- [x] `QName` (1): `length`, `localName`, `uri`, `toString`, `valueOf`
- [x] `RangeError` (1): `length`
- [x] `ReferenceError` (1): `length`
- [x] `RegExp` (4): `multiline`, `lastIndex`, `source`, `exec`, `test`, `length`
- [x] `SecurityError` (13): `length`
- [x] `String` (15): `fromCharCode`, `length`, `charAt`, `charCodeAt`, `concat`, `indexOf`, `lastIndexOf`, `localeCompare`, `match`, `replace`, `search`, `slice`, `split`, `substr`, `substring`, `toLocaleLowerCase`, `toLowerCase`, `toUpperCase`, `toString`, `valueOf`
- [x] `TypeError` (1): `length`
- [x] `XML` (14): `settings`, `hasComplexContent`, `hasSimpleContent`, `attribute`, `child`, `children`, `contains`, `copy`, `length`, `normalize`, `parent`, `text`, `toString`, `toXMLString`, `attributes`, `comments`, `elements`, `valueOf`, `notification`, `setNotification`, `namespace`, `appendChild`, `localName`, `name`, `nodeKind`, `replace`, `setName`
- [x] `XMLList` (9): `length`, `hasComplexContent`, `hasSimpleContent`, `child`, `children`, `contains`, `copy`, `attribute`, `attributes`, `text`, `toXMLString`, `toString`, `comments`, `parent`, `elements`, `normalize`, `appendChild`, `localName`, `name`, `namespace`, `nodeKind`, `replace`, `setName`, `valueOf`
- [x] `escape` (1)
- [x] `int` (15): `MIN_VALUE`, `MAX_VALUE`, `toFixed`, `toString`, `valueOf`, `length`
- [x] `isFinite` (1)
- [x] `isNaN` (2)
- [x] `parseFloat` (1)
- [x] `parseInt` (1)
- [x] `trace` (3)
- [x] `uint` (15): `MIN_VALUE`, `MAX_VALUE`, `toFixed`, `toString`, `valueOf`, `length`

## flash.*

### flash.accessibility

- [x] `flash.accessibility::Accessibility` (1): `sendEvent`, `updateProperties`, `active`
- [x] `flash.accessibility::AccessibilityImplementation` (1): `stub`, `get_accRole`
- [x] `flash.accessibility::AccessibilityProperties` (2): `name`, `description`, `shortcut`, `silent`

### flash.display

- [x] `flash.display::Bitmap` (15): `bitmapData`, `smoothing`
- [x] `flash.display::BitmapData` (14): `height`, `width`, `rect`, `transparent`, `getPixel`, `setPixel`, `getPixel32`, `setPixel32`, `getPixels`, `setPixels`, `getVector`, `copyChannel`, `noise`, `colorTransform`, `getColorBoundsRect`, `scroll`, `lock`, `hitTest`, `unlock`, `copyPixels`, `draw`, `drawWithQuality`, `fillRect`, `dispose`, `applyFilter`, `clone`, `perlinNoise`, `threshold`, `compare`, `merge`, `generateFilterRect`, `encode`
- [x] `flash.display::BitmapDataChannel` (3): `RED`, `ALPHA`
- [x] `flash.display::BlendMode` (3): `NORMAL`, `LAYER`, `ADD`, `DIFFERENCE`, `INVERT`, `OVERLAY`, `HARDLIGHT`, `ALPHA`
- [x] `flash.display::CapsStyle` (2): `ROUND`, `NONE`, `SQUARE`
- [x] `flash.display::DisplayObject` (15): `accessibilityProperties`, `alpha`, `blendMode`, `height`, `scaleY`, `width`, `scaleX`, `x`, `y`, `z`, `rotation`, `rotationX`, `rotationY`, `rotationZ`, `scaleZ`, `scale9Grid`, `name`, `parent`, `root`, `stage`, `visible`, `mouseX`, `mouseY`, `loaderInfo`, `filters`, `transform`, `scrollRect`, `mask`, `opaqueBackground`, `cacheAsBitmap`, `hitTestPoint`, `hitTestObject`, `localToGlobal`, `globalToLocal`, `local3DToGlobal`, `getBounds`, `getRect`, `blendShader`
- [x] `flash.display::DisplayObjectContainer` (15): `numChildren`, `mouseChildren`, `tabChildren`, `addChild`, `addChildAt`, `contains`, `getChildAt`, `getChildByName`, `getChildIndex`, `removeChild`, `removeChildAt`, `removeChildren`, `setChildIndex`, `swapChildren`, `getObjectsUnderPoint`, `areInaccessibleObjectsUnderPoint`
- [x] `flash.display::FrameLabel` (1): `name`, `frame`
- [x] `flash.display::GradientType` (2): `LINEAR`, `RADIAL`
- [x] `flash.display::Graphics` (4): `beginBitmapFill`, `beginFill`, `beginGradientFill`, `clear`, `curveTo`, `drawCircle`, `drawEllipse`, `drawRect`, `drawRoundRect`, `endFill`, `lineStyle`, `lineTo`, `moveTo`, `lineGradientStyle`, `cubicCurveTo`, `copyFrom`, `drawPath`, `drawRoundRectComplex`, `lineBitmapStyle`
- [x] `flash.display::GraphicsGradientFill` (1): `alphas`, `colors`, `matrix`, `ratios`, `type`, `spreadMethod`, `interpolationMethod`
- [x] `flash.display::GraphicsPathCommand` (2): `MOVE_TO`, `LINE_TO`, `CURVE_TO`, `CUBIC_CURVE_TO`
- [x] `flash.display::GraphicsPathWinding` (1): `NON_ZERO`
- [x] `flash.display::GraphicsStroke` (1): `fill`, `miterLimit`, `pixelHinting`, `thickness`, `caps`, `joints`, `scaleMode`
- [x] `flash.display::IBitmapDrawable` (1)
- [x] `flash.display::InteractiveObject` (15): `accessibilityImplementation`, `mouseEnabled`, `requestSoftKeyboard`, `doubleClickEnabled`, `contextMenu`, `tabEnabled`, `tabIndex`, `focusRect`
- [x] `flash.display::JointStyle` (2): `ROUND`, `MITER`
- [x] `flash.display::LineScaleMode` (2): `NORMAL`, `VERTICAL`, `HORIZONTAL`, `NONE`
- [x] `flash.display::Loader` (15): `contentLoaderInfo`, `content`, `load`, `loadBytes`, `unload`, `unloadAndStop`, `close`, `addChild`, `addChildAt`, `removeChild`, `removeChildAt`, `setChildIndex`, `uncaughtErrorEvents`
- [x] `flash.display::LoaderInfo` (13): `applicationDomain`, `bytesLoaded`, `bytesTotal`, `content`, `contentType`, `frameRate`, `height`, `parentAllowsChild`, `url`, `width`, `bytes`, `loader`, `loaderURL`, `parameters`, `sharedEvents`, `childAllowsParent`, `uncaughtErrorEvents`, `dispatchEvent`
- [x] `flash.display::MovieClip` (14): `currentFrame`, `currentFrameLabel`, `currentLabel`, `currentLabels`, `currentScene`, `enabled`, `framesLoaded`, `isPlaying`, `scenes`, `totalFrames`, `addFrameScript`, `gotoAndPlay`, `gotoAndStop`, `stop`, `play`, `prevFrame`, `nextFrame`
- [x] `flash.display::PixelSnapping` (1): `NEVER`, `AUTO`
- [x] `flash.display::Shader` (1): `data`
- [x] `flash.display::Shape` (2): `graphics`
- [x] `flash.display::SimpleButton` (14): `downState`, `enabled`, `hitTestState`, `overState`, `upState`, `useHandCursor`, `soundTransform`
- [x] `flash.display::SpreadMethod` (1): `PAD`, `REPEAT`
- [x] `flash.display::Sprite` (15): `graphics`, `soundTransform`, `buttonMode`, `useHandCursor`, `startDrag`, `stopDrag`, `hitArea`
- [x] `flash.display::Stage` (14): `accessibilityImplementation`, `accessibilityProperties`, `addChild`, `addChildAt`, `addEventListener`, `alpha`, `blendMode`, `cacheAsBitmap`, `contextMenu`, `dispatchEvent`, `filters`, `focusRect`, `hasEventListener`, `height`, `mask`, `mouseChildren`, `mouseEnabled`, `name`, `numChildren`, `opaqueBackground`, `removeChildAt`, `rotation`, `rotationX`, `rotationY`, `rotationZ`, `scale9Grid`, `scaleX`, `scaleY`, `scaleZ`, `scrollRect`, `setChildIndex`, `tabChildren`, `tabEnabled`, `tabIndex`, `transform`, `visible`, `width`, `willTrigger`, `x`, `y`, `z`, `align`, `color`, `displayState`, `focus`, `frameRate`, `fullScreenSourceRect`, `scaleMode`, `stageWidth`, `stageHeight`, `stageFocusRect`, `softKeyboardRect`, `quality`, `invalidate`, `colorCorrection`, `setAspectRatio`
- [x] `flash.display::StageAlign` (1): `TOP`, `LEFT`, `BOTTOM`, `RIGHT`, `TOP_LEFT`, `TOP_RIGHT`, `BOTTOM_LEFT`, `BOTTOM_RIGHT`
- [x] `flash.display::StageAspectRatio` (1): `ANY`, `LANDSCAPE`
- [x] `flash.display::StageDisplayState` (1): `FULL_SCREEN`, `NORMAL`
- [x] `flash.display::StageQuality` (4): `LOW`, `MEDIUM`, `HIGH`, `BEST`
- [x] `flash.display::StageScaleMode` (2): `SHOW_ALL`, `EXACT_FIT`, `NO_SCALE`

### flash.errors

- [x] `flash.errors::IllegalOperationError` (1)

### flash.events

- [x] `flash.events::AsyncErrorEvent` (6): `ASYNC_ERROR`, `error`, `clone`, `toString`
- [x] `flash.events::ContextMenuEvent` (2): `MENU_ITEM_SELECT`, `MENU_SELECT`, `clone`, `toString`
- [x] `flash.events::ErrorEvent` (1): `ERROR`, `errorID`, `clone`, `toString`
- [x] `flash.events::Event` (15): `ACTIVATE`, `ADDED`, `ADDED_TO_STAGE`, `CANCEL`, `CHANGE`, `CLEAR`, `CLOSE`, `COMPLETE`, `CONNECT`, `COPY`, `CUT`, `DEACTIVATE`, `ENTER_FRAME`, `EXIT_FRAME`, `INIT`, `MOUSE_LEAVE`, `OPEN`, `PASTE`, `REMOVED`, `REMOVED_FROM_STAGE`, `RENDER`, `RESIZE`, `SCROLL`, `SELECT`, `SELECT_ALL`, `SOUND_COMPLETE`, `TAB_CHILDREN_CHANGE`, `TAB_ENABLED_CHANGE`, `TAB_INDEX_CHANGE`, `UNLOAD`, `FULLSCREEN`, `bubbles`, `cancelable`, `currentTarget`, `eventPhase`, `target`, `type`, `clone`, `toString`, `formatToString`, `isDefaultPrevented`, `preventDefault`, `stopPropagation`, `stopImmediatePropagation`
- [x] `flash.events::EventDispatcher` (15): `addEventListener`, `removeEventListener`, `hasEventListener`, `dispatchEvent`, `willTrigger`, `toString`
- [x] `flash.events::EventPhase` (1): `AT_TARGET`, `BUBBLING_PHASE`
- [x] `flash.events::FocusEvent` (12): `FOCUS_IN`, `FOCUS_OUT`, `KEY_FOCUS_CHANGE`, `MOUSE_FOCUS_CHANGE`, `relatedObject`, `shiftKey`, `keyCode`, `direction`, `clone`, `toString`
- [x] `flash.events::FullScreenEvent` (1): `FULL_SCREEN`, `clone`, `toString`, `fullScreen`, `interactive`
- [x] `flash.events::GestureEvent` (1): `GESTURE_TWO_FINGER_TAP`, `localX`, `localY`, `ctrlKey`, `altKey`, `shiftKey`, `clone`, `toString`, `updateAfterEvent`, `stageX`, `stageY`
- [x] `flash.events::HTTPStatusEvent` (4): `HTTP_STATUS`, `clone`, `toString`, `status`
- [x] `flash.events::IEventDispatcher` (1)
- [x] `flash.events::IMEEvent` (1): `clone`, `toString`
- [x] `flash.events::IOErrorEvent` (15): `IO_ERROR`, `clone`, `toString`
- [x] `flash.events::KeyboardEvent` (15): `KEY_DOWN`, `KEY_UP`, `charCode`, `keyCode`, `keyLocation`, `ctrlKey`, `altKey`, `shiftKey`, `clone`, `toString`, `updateAfterEvent`
- [x] `flash.events::MouseEvent` (15): `CLICK`, `DOUBLE_CLICK`, `MOUSE_DOWN`, `MOUSE_MOVE`, `MOUSE_OUT`, `MOUSE_OVER`, `MOUSE_UP`, `MOUSE_WHEEL`, `ROLL_OUT`, `ROLL_OVER`, `clone`, `toString`, `relatedObject`, `localX`, `localY`, `delta`, `buttonDown`, `altKey`, `ctrlKey`, `shiftKey`, `updateAfterEvent`, `stageX`, `stageY`
- [x] `flash.events::NetStatusEvent` (8): `NET_STATUS`, `info`, `clone`, `toString`
- [x] `flash.events::PressAndTapGestureEvent` (1): `GESTURE_PRESS_AND_TAP`, `clone`, `toString`
- [x] `flash.events::ProgressEvent` (4): `PROGRESS`, `SOCKET_DATA`, `bytesLoaded`, `bytesTotal`, `clone`, `toString`
- [x] `flash.events::SecurityErrorEvent` (13): `SECURITY_ERROR`, `clone`, `toString`
- [x] `flash.events::SoftKeyboardEvent` (1): `SOFT_KEYBOARD_ACTIVATE`, `SOFT_KEYBOARD_ACTIVATING`, `SOFT_KEYBOARD_DEACTIVATE`, `clone`, `toString`, `relatedObject`
- [x] `flash.events::TextEvent` (12): `LINK`, `TEXT_INPUT`, `text`, `clone`, `toString`
- [x] `flash.events::TimerEvent` (14): `TIMER`, `TIMER_COMPLETE`, `clone`, `toString`, `updateAfterEvent`
- [x] `flash.events::TouchEvent` (1): `TOUCH_BEGIN`, `TOUCH_END`, `TOUCH_MOVE`, `TOUCH_OUT`, `TOUCH_OVER`, `TOUCH_ROLL_OUT`, `TOUCH_ROLL_OVER`, `TOUCH_TAP`, `clone`, `toString`, `updateAfterEvent`, `localX`, `localY`, `relatedObject`, `ctrlKey`, `altKey`, `shiftKey`, `stageX`, `stageY`
- [x] `flash.events::TransformGestureEvent` (1): `GESTURE_PAN`, `GESTURE_ROTATE`, `GESTURE_SWIPE`, `GESTURE_ZOOM`, `clone`, `toString`, `offsetX`, `offsetY`, `rotation`, `scaleX`, `scaleY`, `velocity`
- [x] `flash.events::UncaughtErrorEvent` (2): `UNCAUGHT_ERROR`, `clone`, `toString`, `error`

### flash.external

- [x] `flash.external::ExternalInterface` (10): `available`, `addCallback`, `call`, `objectID`

### flash.filters

- [x] `flash.filters::BevelFilter` (1): `angle`, `blurX`, `blurY`, `distance`, `knockout`, `quality`, `shadowColor`, `type`, `clone`
- [x] `flash.filters::BitmapFilter` (3): `clone`
- [x] `flash.filters::BitmapFilterQuality` (2): `LOW`, `MEDIUM`, `HIGH`
- [x] `flash.filters::BlurFilter` (4): `blurX`, `blurY`, `quality`, `clone`
- [x] `flash.filters::ColorMatrixFilter` (12): `matrix`, `clone`
- [x] `flash.filters::DropShadowFilter` (12): `alpha`, `angle`, `blurX`, `blurY`, `color`, `distance`, `inner`, `knockout`, `quality`, `clone`
- [x] `flash.filters::GlowFilter` (14): `alpha`, `blurX`, `blurY`, `color`, `inner`, `knockout`, `quality`, `clone`
- [x] `flash.filters::ShaderFilter` (1): `shader`

### flash.geom

- [x] `flash.geom::ColorTransform` (12): `redMultiplier`, `greenMultiplier`, `blueMultiplier`, `alphaMultiplier`, `redOffset`, `greenOffset`, `blueOffset`, `alphaOffset`, `color`, `concat`, `toString`
- [x] `flash.geom::Matrix` (14): `a`, `b`, `c`, `d`, `tx`, `ty`, `clone`, `concat`, `copyFrom`, `createGradientBox`, `identity`, `invert`, `rotate`, `scale`, `toString`, `transformPoint`, `translate`
- [x] `flash.geom::Matrix3D` (3): `rawData`, `position`, `identity`, `invert`, `append`, `appendTranslation`, `prepend`, `prependTranslation`, `prependScale`, `prependRotation`, `transformVector`, `decompose`, `recompose`, `copyFrom`, `clone`, `interpolate`
- [x] `flash.geom::PerspectiveProjection` (1): `fieldOfView`, `focalLength`, `projectionCenter`, `toMatrix3D`
- [x] `flash.geom::Point` (14): `x`, `y`, `length`, `toString`, `add`, `subtract`, `clone`, `copyFrom`, `equals`, `normalize`, `offset`, `distance`, `interpolate`
- [x] `flash.geom::Rectangle` (15): `x`, `y`, `width`, `height`, `left`, `right`, `top`, `bottom`, `topLeft`, `bottomRight`, `size`, `clone`, `isEmpty`, `setEmpty`, `inflate`, `offset`, `contains`, `containsRect`, `intersection`, `intersects`, `union`, `equals`, `toString`, `copyFrom`
- [x] `flash.geom::Transform` (2): `colorTransform`, `matrix`, `concatenatedMatrix`, `matrix3D`, `perspectiveProjection`, `getRelativeMatrix3D`
- [x] `flash.geom::Utils3D` (1): `projectVector`
- [x] `flash.geom::Vector3D` (3): `distance`, `w`, `x`, `y`, `z`, `length`, `toString`, `add`, `subtract`, `clone`, `copyFrom`, `equals`, `normalize`, `dotProduct`

### flash.media

- [x] `flash.media::Sound` (15): `bytesLoaded`, `bytesTotal`, `url`, `length`, `play`, `extract`, `close`, `load`
- [x] `flash.media::SoundChannel` (15): `position`, `soundTransform`, `stop`
- [x] `flash.media::SoundLoaderContext` (1): `checkPolicyFile`
- [x] `flash.media::SoundMixer` (9): `soundTransform`, `stopAll`
- [x] `flash.media::SoundTransform` (15): `volume`, `pan`
- [x] `flash.media::StageWebView` (1)

### flash.net

- [x] `flash.net::FileFilter` (11): `description`
- [x] `flash.net::FileReference` (11): `data`, `name`, `size`, `type`, `browse`, `cancel`, `download`, `load`, `save`
- [x] `flash.net::LocalConnection` (9): `isSupported`, `close`, `connect`, `send`, `client`, `allowDomain`, `allowInsecureDomain`
- [x] `flash.net::NetConnection` (1): `connect`, `call`, `close`, `connected`, `uri`, `objectEncoding`, `client`
- [x] `flash.net::ObjectEncoding` (7): `AMF3`, `DEFAULT`
- [x] `flash.net::Responder` (1)
- [x] `flash.net::SharedObject` (15): `getLocal`, `size`, `objectEncoding`, `flush`, `close`, `clear`, `setProperty`, `data`
- [x] `flash.net::SharedObjectFlushStatus` (7): `FLUSHED`, `PENDING`
- [x] `flash.net::Socket` (1): `connect`, `close`, `bytesAvailable`, `endian`, `connected`, `objectEncoding`, `flush`, `readBoolean`, `readByte`, `readBytes`, `readDouble`, `readFloat`, `readInt`, `readObject`, `readUnsignedByte`, `readUnsignedInt`, `readUTF`, `readUTFBytes`, `writeByte`, `writeBytes`, `writeDouble`, `writeInt`, `writeObject`, `writeShort`, `writeUnsignedInt`, `writeUTF`, `writeUTFBytes`
- [x] `flash.net::URLLoader` (14): `data`, `dataFormat`, `bytesLoaded`, `bytesTotal`, `load`, `close`
- [x] `flash.net::URLLoaderDataFormat` (8): `BINARY`, `VARIABLES`
- [x] `flash.net::URLRequest` (15): `url`, `method`, `data`, `contentType`, `requestHeaders`, `digest`
- [x] `flash.net::URLRequestHeader` (8): `name`, `value`
- [x] `flash.net::URLRequestMethod` (10): `POST`, `GET`, `DELETE`
- [x] `flash.net::URLVariables` (13): `toString`
- [x] `flash.net::navigateToURL` (15)
- [x] `flash.net::registerClassAlias` (2)

### flash.system

- [x] `flash.system::ApplicationDomain` (3): `currentDomain`, `domainMemory`, `parentDomain`, `getDefinition`, `hasDefinition`
- [x] `flash.system::Capabilities` (14): `cpuArchitecture`, `hasAccessibility`, `hasIME`, `isDebugger`, `language`, `manufacturer`, `os`, `playerType`, `screenDPI`, `screenResolutionY`, `screenResolutionX`, `serverString`, `touchscreenType`, `version`
- [x] `flash.system::IME` (12): `isSupported`, `enabled`, `conversionMode`
- [x] `flash.system::IMEConversionMode` (12): `UNKNOWN`
- [x] `flash.system::LoaderContext` (2): `applicationDomain`, `checkPolicyFile`, `parameters`, `securityDomain`
- [x] `flash.system::Security` (14): `sandboxType`, `allowDomain`, `allowInsecureDomain`, `loadPolicyFile`, `REMOTE`
- [x] `flash.system::SecurityDomain` (1): `currentDomain`
- [x] `flash.system::System` (6): `gc`, `pauseForGCIfCollectionImminent`, `totalMemory`

### flash.text.engine

- [x] `flash.text.engine::BreakOpportunity` (1): `ALL`, `ANY`, `AUTO`, `NONE`
- [x] `flash.text.engine::CFFHinting` (1): `HORIZONTAL_STEM`, `NONE`
- [x] `flash.text.engine::ContentElement` (1): `GRAPHIC_ELEMENT`, `userData`, `text`, `rawText`, `textBlock`, `textBlockBeginIndex`, `groupElement`, `elementFormat`, `textRotation`
- [x] `flash.text.engine::DigitCase` (1): `DEFAULT`, `LINING`, `OLD_STYLE`
- [x] `flash.text.engine::DigitWidth` (1): `DEFAULT`, `PROPORTIONAL`, `TABULAR`
- [x] `flash.text.engine::EastAsianJustifier` (1): `justificationStyle`, `clone`
- [x] `flash.text.engine::ElementFormat` (1): `alignmentBaseline`, `alpha`, `baselineShift`, `breakOpportunity`, `color`, `digitCase`, `digitWidth`, `dominantBaseline`, `fontDescription`, `fontSize`, `kerning`, `ligatureLevel`, `locale`, `textRotation`, `trackingLeft`, `trackingRight`, `typographicCase`, `locked`, `clone`, `getFontMetrics`
- [x] `flash.text.engine::FontDescription` (1): `fontName`, `fontWeight`, `fontPosture`, `fontLookup`, `renderingMode`, `cffHinting`, `locked`, `clone`
- [x] `flash.text.engine::FontLookup` (1): `DEVICE`, `EMBEDDED_CFF`
- [x] `flash.text.engine::FontMetrics` (1): `emBox`, `strikethroughOffset`, `strikethroughThickness`, `underlineOffset`, `underlineThickness`, `subscriptOffset`, `subscriptScale`, `superscriptOffset`, `superscriptScale`
- [x] `flash.text.engine::FontPosture` (1): `ITALIC`, `NORMAL`
- [x] `flash.text.engine::FontWeight` (1): `BOLD`, `NORMAL`
- [x] `flash.text.engine::GraphicElement` (1): `elementHeight`, `elementWidth`, `graphic`
- [x] `flash.text.engine::GroupElement` (1): `getElementAt`, `getElementIndex`, `replaceElements`, `splitTextElement`
- [x] `flash.text.engine::JustificationStyle` (1): `PRIORITIZE_LEAST_ADJUSTMENT`, `PUSH_IN_KINSOKU`, `PUSH_OUT_ONLY`
- [x] `flash.text.engine::Kerning` (1): `AUTO`, `OFF`, `ON`
- [x] `flash.text.engine::LigatureLevel` (1): `COMMON`, `EXOTIC`, `MINIMUM`, `NONE`, `UNCOMMON`
- [x] `flash.text.engine::LineJustification` (1): `ALL_BUT_LAST`, `ALL_INCLUDING_LAST`, `UNJUSTIFIED`
- [x] `flash.text.engine::RenderingMode` (1): `CFF`, `NORMAL`
- [x] `flash.text.engine::SpaceJustifier` (1): `letterSpacing`, `minimumSpacing`, `maximumSpacing`, `optimumSpacing`, `clone`
- [x] `flash.text.engine::TabAlignment` (1): `CENTER`, `DECIMAL`, `END`, `START`
- [x] `flash.text.engine::TabStop` (1): `alignment`, `position`, `decimalAlignmentToken`
- [x] `flash.text.engine::TextBaseline` (1): `ASCENT`, `DESCENT`, `IDEOGRAPHIC_BOTTOM`, `IDEOGRAPHIC_CENTER`, `IDEOGRAPHIC_TOP`, `ROMAN`, `USE_DOMINANT_BASELINE`
- [x] `flash.text.engine::TextBlock` (1): `userData`, `baselineZero`, `bidiLevel`, `lineRotation`, `tabStops`, `textJustifier`, `content`, `createTextLine`, `recreateTextLine`, `textLineCreationResult`, `firstLine`, `lastLine`, `releaseLines`
- [x] `flash.text.engine::TextElement` (1): `text`, `replaceText`
- [x] `flash.text.engine::TextLine` (1): `MAX_LINE_WIDTH`, `userData`, `rawTextLength`, `textBlockBeginIndex`, `specifiedWidth`, `textBlock`, `ascent`, `descent`, `unjustifiedTextWidth`, `textWidth`, `textHeight`, `validity`, `hasGraphicElement`, `atomCount`, `previousLine`, `nextLine`, `getBaselinePosition`, `getAtomIndexAtCharIndex`, `getAtomBidiLevel`, `getAtomBounds`, `getAtomTextBlockBeginIndex`, `getAtomTextBlockEndIndex`, `getAtomTextRotation`, `getAtomWordBoundaryOnLeft`, `flushAtomData`, `contextMenu`, `focusRect`, `tabChildren`, `tabEnabled`, `tabIndex`
- [x] `flash.text.engine::TextLineCreationResult` (1): `COMPLETE`, `EMERGENCY`
- [x] `flash.text.engine::TextLineValidity` (1): `INVALID`, `POSSIBLY_INVALID`, `STATIC`, `VALID`
- [x] `flash.text.engine::TextRotation` (1): `AUTO`, `ROTATE_0`, `ROTATE_180`, `ROTATE_270`, `ROTATE_90`
- [x] `flash.text.engine::TypographicCase` (1): `CAPS_AND_SMALL_CAPS`, `DEFAULT`, `LOWERCASE`, `SMALL_CAPS`, `UPPERCASE`

### flash.text

- [x] `flash.text::AntiAliasType` (12): `ADVANCED`, `NORMAL`
- [x] `flash.text::Font` (8): `enumerateFonts`, `fontName`, `fontStyle`, `fontType`
- [x] `flash.text::FontType` (1): `EMBEDDED_CFF`, `DEVICE`
- [x] `flash.text::GridFitType` (11): `NONE`, `PIXEL`, `SUBPIXEL`
- [x] `flash.text::StyleSheet` (2): `clear`, `getStyle`, `setStyle`, `transform`
- [x] `flash.text::TextField` (15): `alwaysShowSelection`, `autoSize`, `background`, `backgroundColor`, `border`, `borderColor`, `condenseWhite`, `defaultTextFormat`, `displayAsPassword`, `embedFonts`, `htmlText`, `length`, `maxScrollH`, `maxScrollV`, `maxChars`, `mouseWheelEnabled`, `multiline`, `restrict`, `scrollH`, `scrollV`, `selectable`, `styleSheet`, `text`, `textColor`, `textHeight`, `textWidth`, `type`, `wordWrap`, `antiAliasType`, `gridFitType`, `thickness`, `sharpness`, `numLines`, `caretIndex`, `selectionBeginIndex`, `selectionEndIndex`, `appendText`, `getLineMetrics`, `getTextFormat`, `setTextFormat`, `replaceText`, `setSelection`, `getCharBoundaries`, `getLineIndexOfChar`, `textInteractionMode`
- [x] `flash.text::TextFieldAutoSize` (3): `NONE`, `LEFT`, `CENTER`, `RIGHT`
- [x] `flash.text::TextFieldType` (13): `INPUT`, `DYNAMIC`
- [x] `flash.text::TextFormat` (14): `align`, `blockIndent`, `bold`, `bullet`, `color`, `display`, `font`, `indent`, `italic`, `kerning`, `leading`, `leftMargin`, `letterSpacing`, `rightMargin`, `size`, `tabStops`, `target`, `underline`, `url`
- [x] `flash.text::TextFormatAlign` (14): `LEFT`, `CENTER`, `RIGHT`, `JUSTIFY`, `START`, `END`
- [x] `flash.text::TextInteractionMode` (1): `NORMAL`, `SELECTION`
- [x] `flash.text::TextLineMetrics` (12): `x`, `width`, `height`, `ascent`, `descent`, `leading`
- [x] `flash.text::TextSnapshot` (1): `getText`

### flash.ui

- [x] `flash.ui::ContextMenu` (3): `customItems`, `hideBuiltInItems`, `builtInItems`, `clipboardItems`, `clipboardMenu`, `isSupported`
- [x] `flash.ui::ContextMenuClipboardItems` (1): `clear`, `copy`, `cut`, `paste`, `selectAll`, `clone`
- [x] `flash.ui::ContextMenuItem` (3): `caption`, `separatorBefore`, `visible`, `clone`
- [x] `flash.ui::Keyboard` (13): `BACKSPACE`, `TAB`, `ENTER`, `SHIFT`, `CONTROL`, `CAPS_LOCK`, `ESCAPE`, `SPACE`, `PAGE_UP`, `PAGE_DOWN`, `END`, `HOME`, `LEFT`, `UP`, `RIGHT`, `DOWN`, `INSERT`, `DELETE`, `I`, `K`, `M`, `R`, `X`, `Y`, `Z`, `NUMPAD_0`, `NUMPAD_1`, `NUMPAD_2`, `NUMPAD_3`, `NUMPAD_4`, `NUMPAD_5`, `NUMPAD_6`, `NUMPAD_7`, `NUMPAD_8`, `NUMPAD_9`, `NUMPAD_MULTIPLY`, `NUMPAD_ADD`, `NUMPAD_ENTER`, `NUMPAD_SUBTRACT`, `NUMPAD_DECIMAL`, `NUMPAD_DIVIDE`, `F1`, `F2`, `F3`, `F4`, `F5`, `F6`, `F7`, `F8`, `F9`, `F11`, `F12`, `F13`, `F14`, `F15`, `MINUS`, `PERIOD`, `QUOTE`, `SETUP`, `EXIT`, `INPUT`, `RED`, `STOP`, `LAST`, `PAUSE`
- [x] `flash.ui::Mouse` (11): `hide`, `show`, `cursor`
- [x] `flash.ui::MouseCursor` (1): `ARROW`, `AUTO`, `BUTTON`, `IBEAM`
- [x] `flash.ui::Multitouch` (1): `inputMode`
- [x] `flash.ui::MultitouchInputMode` (1): `NONE`, `TOUCH_POINT`

### flash.utils

- [x] `flash.utils::ByteArray` (15): `bytesAvailable`, `endian`, `length`, `objectEncoding`, `position`, `clear`, `deflate`, `compress`, `inflate`, `uncompress`, `toString`, `readBoolean`, `readByte`, `readBytes`, `readDouble`, `readFloat`, `readInt`, `readObject`, `readUnsignedByte`, `readUnsignedInt`, `readUTF`, `readUTFBytes`, `writeByte`, `writeBytes`, `writeDouble`, `writeInt`, `writeShort`, `writeUnsignedInt`, `writeUTF`, `writeUTFBytes`, `writeObject`
- [x] `flash.utils::Dictionary` (14)
- [x] `flash.utils::Endian` (10): `LITTLE_ENDIAN`
- [x] `flash.utils::IDataInput` (1)
- [x] `flash.utils::IDataOutput` (1)
- [x] `flash.utils::Proxy` (10): `getProperty`, `setProperty`, `nextValue`
- [x] `flash.utils::Timer` (14): `currentCount`, `delay`, `repeatCount`, `running`, `reset`, `stop`, `start`
- [x] `flash.utils::describeType` (8)
- [x] `flash.utils::getDefinitionByName` (14)
- [x] `flash.utils::getQualifiedClassName` (14)
- [x] `flash.utils::getQualifiedSuperclassName` (12)
- [x] `flash.utils::getTimer` (15)
- [x] `flash.utils::setInterval` (1)
- [x] `flash.utils::setTimeout` (8)

### flash.xml

- [x] `flash.xml::XMLNode` (1): `attributes`, `appendChild`, `localName`, `toString`
