# AVM2 coverage

The checklist of plan 4: every `flash.*` and top-level class the 15 AS3 games name (from `census/census.json`, plus the two SWFs Bloons TD 3 and Happy Wheels unpack at run time and the `resources.swf` Plants vs. Zombies downloads), each with the members whose names the games use. Member names are matched by name only, so a line may list a member a game uses on a class of its own. The number is how many games name the class. `display3D` (Stage3D) appears in none of them.

## Top level

- [ ] `ArgumentError` (3): `length`
- [ ] `Array` (15): `CASEINSENSITIVE`, `DESCENDING`, `RETURNINDEXEDARRAY`, `NUMERIC`, `concat`, `filter`, `indexOf`, `join`, `lastIndexOf`, `length`, `map`, `pop`, `push`, `reverse`, `shift`, `slice`, `sort`, `sortOn`, `splice`, `unshift`
- [ ] `Boolean` (15): `toString`, `valueOf`, `length`
- [ ] `Class` (15): `prototype`, `length`
- [ ] `Date` (14): `length`, `parse`, `UTC`, `valueOf`, `toString`, `getDay`, `getTime`, `getFullYear`, `getMonth`, `getDate`, `getHours`, `getMinutes`, `getSeconds`, `getUTCFullYear`, `getUTCMonth`, `getUTCDate`, `getUTCHours`, `getUTCMinutes`, `getUTCSeconds`, `fullYear`, `month`, `date`, `minutes`, `seconds`, `time`, `day`
- [ ] `Error` (15): `name`, `message`, `errorID`, `getStackTrace`, `length`
- [ ] `Function` (15): `length`, `prototype`, `apply`, `call`
- [ ] `JSON` (1): `parse`, `stringify`
- [ ] `Math` (15): `PI`, `abs`, `acos`, `asin`, `atan`, `ceil`, `cos`, `exp`, `floor`, `log`, `round`, `sin`, `sqrt`, `tan`, `atan2`, `pow`, `max`, `min`, `random`
- [ ] `Namespace` (4): `uri`, `toString`, `valueOf`, `length`
- [ ] `Number` (15): `MAX_VALUE`, `MIN_VALUE`, `NaN`, `NEGATIVE_INFINITY`, `POSITIVE_INFINITY`, `PI`, `abs`, `acos`, `asin`, `atan`, `atan2`, `ceil`, `cos`, `exp`, `floor`, `log`, `max`, `min`, `pow`, `random`, `round`, `sin`, `sqrt`, `tan`, `toFixed`, `toString`, `valueOf`, `length`
- [ ] `Object` (15): `hasOwnProperty`, `length`
- [ ] `QName` (1): `length`, `localName`, `uri`, `toString`, `valueOf`
- [ ] `RangeError` (1): `length`
- [ ] `ReferenceError` (1): `length`
- [ ] `RegExp` (4): `multiline`, `lastIndex`, `source`, `exec`, `test`, `length`
- [ ] `SecurityError` (13): `length`
- [ ] `String` (15): `fromCharCode`, `length`, `charAt`, `charCodeAt`, `concat`, `indexOf`, `lastIndexOf`, `localeCompare`, `match`, `replace`, `search`, `slice`, `split`, `substr`, `substring`, `toLocaleLowerCase`, `toLowerCase`, `toUpperCase`, `toString`, `valueOf`
- [ ] `TypeError` (1): `length`
- [ ] `XML` (14): `settings`, `hasComplexContent`, `hasSimpleContent`, `attribute`, `child`, `children`, `contains`, `copy`, `length`, `normalize`, `parent`, `text`, `toString`, `toXMLString`, `attributes`, `comments`, `elements`, `valueOf`, `notification`, `setNotification`, `namespace`, `appendChild`, `localName`, `name`, `nodeKind`, `replace`, `setName`
- [ ] `XMLList` (9): `length`, `hasComplexContent`, `hasSimpleContent`, `child`, `children`, `contains`, `copy`, `attribute`, `attributes`, `text`, `toXMLString`, `toString`, `comments`, `parent`, `elements`, `normalize`, `appendChild`, `localName`, `name`, `namespace`, `nodeKind`, `replace`, `setName`, `valueOf`
- [ ] `escape` (1)
- [ ] `int` (15): `MIN_VALUE`, `MAX_VALUE`, `toFixed`, `toString`, `valueOf`, `length`
- [ ] `isFinite` (1)
- [ ] `isNaN` (2)
- [ ] `parseFloat` (1)
- [ ] `parseInt` (1)
- [ ] `trace` (3)
- [ ] `uint` (15): `MIN_VALUE`, `MAX_VALUE`, `toFixed`, `toString`, `valueOf`, `length`

## flash.*

### flash.accessibility

- [ ] `flash.accessibility::Accessibility` (1): `sendEvent`, `updateProperties`, `active`
- [ ] `flash.accessibility::AccessibilityImplementation` (1): `stub`, `get_accRole`
- [ ] `flash.accessibility::AccessibilityProperties` (2): `name`, `description`, `shortcut`, `silent`

### flash.display

- [ ] `flash.display::Bitmap` (15): `bitmapData`, `smoothing`
- [ ] `flash.display::BitmapData` (14): `height`, `width`, `rect`, `transparent`, `getPixel`, `setPixel`, `getPixel32`, `setPixel32`, `getPixels`, `setPixels`, `getVector`, `copyChannel`, `noise`, `colorTransform`, `getColorBoundsRect`, `scroll`, `lock`, `hitTest`, `unlock`, `copyPixels`, `draw`, `drawWithQuality`, `fillRect`, `dispose`, `applyFilter`, `clone`, `perlinNoise`, `threshold`, `compare`, `merge`, `generateFilterRect`, `encode`
- [ ] `flash.display::BitmapDataChannel` (3): `RED`, `ALPHA`
- [ ] `flash.display::BlendMode` (3): `NORMAL`, `LAYER`, `ADD`, `DIFFERENCE`, `INVERT`, `OVERLAY`, `HARDLIGHT`, `ALPHA`
- [ ] `flash.display::CapsStyle` (2): `ROUND`, `NONE`, `SQUARE`
- [ ] `flash.display::DisplayObject` (15): `accessibilityProperties`, `alpha`, `blendMode`, `height`, `scaleY`, `width`, `scaleX`, `x`, `y`, `z`, `rotation`, `rotationX`, `rotationY`, `rotationZ`, `scaleZ`, `scale9Grid`, `name`, `parent`, `root`, `stage`, `visible`, `mouseX`, `mouseY`, `loaderInfo`, `filters`, `transform`, `scrollRect`, `mask`, `opaqueBackground`, `cacheAsBitmap`, `hitTestPoint`, `hitTestObject`, `localToGlobal`, `globalToLocal`, `local3DToGlobal`, `getBounds`, `getRect`, `blendShader`
- [ ] `flash.display::DisplayObjectContainer` (15): `numChildren`, `mouseChildren`, `tabChildren`, `addChild`, `addChildAt`, `contains`, `getChildAt`, `getChildByName`, `getChildIndex`, `removeChild`, `removeChildAt`, `removeChildren`, `setChildIndex`, `swapChildren`, `getObjectsUnderPoint`, `areInaccessibleObjectsUnderPoint`
- [ ] `flash.display::FrameLabel` (1): `name`, `frame`
- [ ] `flash.display::GradientType` (2): `LINEAR`, `RADIAL`
- [ ] `flash.display::Graphics` (4): `beginBitmapFill`, `beginFill`, `beginGradientFill`, `clear`, `curveTo`, `drawCircle`, `drawEllipse`, `drawRect`, `drawRoundRect`, `endFill`, `lineStyle`, `lineTo`, `moveTo`, `lineGradientStyle`, `cubicCurveTo`, `copyFrom`, `drawPath`, `drawRoundRectComplex`, `lineBitmapStyle`
- [ ] `flash.display::GraphicsGradientFill` (1): `alphas`, `colors`, `matrix`, `ratios`, `type`, `spreadMethod`, `interpolationMethod`
- [ ] `flash.display::GraphicsPathCommand` (2): `MOVE_TO`, `LINE_TO`, `CURVE_TO`, `CUBIC_CURVE_TO`
- [ ] `flash.display::GraphicsPathWinding` (1): `NON_ZERO`
- [ ] `flash.display::GraphicsStroke` (1): `fill`, `miterLimit`, `pixelHinting`, `thickness`, `caps`, `joints`, `scaleMode`
- [ ] `flash.display::IBitmapDrawable` (1)
- [ ] `flash.display::InteractiveObject` (15): `accessibilityImplementation`, `mouseEnabled`, `requestSoftKeyboard`, `doubleClickEnabled`, `contextMenu`, `tabEnabled`, `tabIndex`, `focusRect`
- [ ] `flash.display::JointStyle` (2): `ROUND`, `MITER`
- [ ] `flash.display::LineScaleMode` (2): `NORMAL`, `VERTICAL`, `HORIZONTAL`, `NONE`
- [ ] `flash.display::Loader` (15): `contentLoaderInfo`, `content`, `load`, `loadBytes`, `unload`, `unloadAndStop`, `close`, `addChild`, `addChildAt`, `removeChild`, `removeChildAt`, `setChildIndex`, `uncaughtErrorEvents`
- [ ] `flash.display::LoaderInfo` (13): `applicationDomain`, `bytesLoaded`, `bytesTotal`, `content`, `contentType`, `frameRate`, `height`, `parentAllowsChild`, `url`, `width`, `bytes`, `loader`, `loaderURL`, `parameters`, `sharedEvents`, `childAllowsParent`, `uncaughtErrorEvents`, `dispatchEvent`
- [ ] `flash.display::MovieClip` (14): `currentFrame`, `currentFrameLabel`, `currentLabel`, `currentLabels`, `currentScene`, `enabled`, `framesLoaded`, `isPlaying`, `scenes`, `totalFrames`, `addFrameScript`, `gotoAndPlay`, `gotoAndStop`, `stop`, `play`, `prevFrame`, `nextFrame`
- [ ] `flash.display::PixelSnapping` (1): `NEVER`, `AUTO`
- [ ] `flash.display::Shader` (1): `data`
- [ ] `flash.display::Shape` (2): `graphics`
- [ ] `flash.display::SimpleButton` (14): `downState`, `enabled`, `hitTestState`, `overState`, `upState`, `useHandCursor`, `soundTransform`
- [ ] `flash.display::SpreadMethod` (1): `PAD`, `REPEAT`
- [ ] `flash.display::Sprite` (15): `graphics`, `soundTransform`, `buttonMode`, `useHandCursor`, `startDrag`, `stopDrag`, `hitArea`
- [ ] `flash.display::Stage` (14): `accessibilityImplementation`, `accessibilityProperties`, `addChild`, `addChildAt`, `addEventListener`, `alpha`, `blendMode`, `cacheAsBitmap`, `contextMenu`, `dispatchEvent`, `filters`, `focusRect`, `hasEventListener`, `height`, `mask`, `mouseChildren`, `mouseEnabled`, `name`, `numChildren`, `opaqueBackground`, `removeChildAt`, `rotation`, `rotationX`, `rotationY`, `rotationZ`, `scale9Grid`, `scaleX`, `scaleY`, `scaleZ`, `scrollRect`, `setChildIndex`, `tabChildren`, `tabEnabled`, `tabIndex`, `transform`, `visible`, `width`, `willTrigger`, `x`, `y`, `z`, `align`, `color`, `displayState`, `focus`, `frameRate`, `fullScreenSourceRect`, `scaleMode`, `stageWidth`, `stageHeight`, `stageFocusRect`, `softKeyboardRect`, `quality`, `invalidate`, `colorCorrection`, `setAspectRatio`
- [ ] `flash.display::StageAlign` (1): `TOP`, `LEFT`, `BOTTOM`, `RIGHT`, `TOP_LEFT`, `TOP_RIGHT`, `BOTTOM_LEFT`, `BOTTOM_RIGHT`
- [ ] `flash.display::StageAspectRatio` (1): `ANY`, `LANDSCAPE`
- [ ] `flash.display::StageDisplayState` (1): `FULL_SCREEN`, `NORMAL`
- [ ] `flash.display::StageQuality` (4): `LOW`, `MEDIUM`, `HIGH`, `BEST`
- [ ] `flash.display::StageScaleMode` (2): `SHOW_ALL`, `EXACT_FIT`, `NO_SCALE`

### flash.errors

- [ ] `flash.errors::IllegalOperationError` (1)

### flash.events

- [ ] `flash.events::AsyncErrorEvent` (6): `ASYNC_ERROR`, `error`, `clone`, `toString`
- [ ] `flash.events::ContextMenuEvent` (2): `MENU_ITEM_SELECT`, `MENU_SELECT`, `clone`, `toString`
- [ ] `flash.events::ErrorEvent` (1): `ERROR`, `errorID`, `clone`, `toString`
- [ ] `flash.events::Event` (15): `ACTIVATE`, `ADDED`, `ADDED_TO_STAGE`, `CANCEL`, `CHANGE`, `CLEAR`, `CLOSE`, `COMPLETE`, `CONNECT`, `COPY`, `CUT`, `DEACTIVATE`, `ENTER_FRAME`, `EXIT_FRAME`, `INIT`, `MOUSE_LEAVE`, `OPEN`, `PASTE`, `REMOVED`, `REMOVED_FROM_STAGE`, `RENDER`, `RESIZE`, `SCROLL`, `SELECT`, `SELECT_ALL`, `SOUND_COMPLETE`, `TAB_CHILDREN_CHANGE`, `TAB_ENABLED_CHANGE`, `TAB_INDEX_CHANGE`, `UNLOAD`, `FULLSCREEN`, `bubbles`, `cancelable`, `currentTarget`, `eventPhase`, `target`, `type`, `clone`, `toString`, `formatToString`, `isDefaultPrevented`, `preventDefault`, `stopPropagation`, `stopImmediatePropagation`
- [ ] `flash.events::EventDispatcher` (15): `addEventListener`, `removeEventListener`, `hasEventListener`, `dispatchEvent`, `willTrigger`, `toString`
- [ ] `flash.events::EventPhase` (1): `AT_TARGET`, `BUBBLING_PHASE`
- [ ] `flash.events::FocusEvent` (12): `FOCUS_IN`, `FOCUS_OUT`, `KEY_FOCUS_CHANGE`, `MOUSE_FOCUS_CHANGE`, `relatedObject`, `shiftKey`, `keyCode`, `direction`, `clone`, `toString`
- [ ] `flash.events::FullScreenEvent` (1): `FULL_SCREEN`, `clone`, `toString`, `fullScreen`, `interactive`
- [ ] `flash.events::GestureEvent` (1): `GESTURE_TWO_FINGER_TAP`, `localX`, `localY`, `ctrlKey`, `altKey`, `shiftKey`, `clone`, `toString`, `updateAfterEvent`, `stageX`, `stageY`
- [ ] `flash.events::HTTPStatusEvent` (4): `HTTP_STATUS`, `clone`, `toString`, `status`
- [ ] `flash.events::IEventDispatcher` (1)
- [ ] `flash.events::IMEEvent` (1): `clone`, `toString`
- [ ] `flash.events::IOErrorEvent` (15): `IO_ERROR`, `clone`, `toString`
- [ ] `flash.events::KeyboardEvent` (15): `KEY_DOWN`, `KEY_UP`, `charCode`, `keyCode`, `keyLocation`, `ctrlKey`, `altKey`, `shiftKey`, `clone`, `toString`, `updateAfterEvent`
- [ ] `flash.events::MouseEvent` (15): `CLICK`, `DOUBLE_CLICK`, `MOUSE_DOWN`, `MOUSE_MOVE`, `MOUSE_OUT`, `MOUSE_OVER`, `MOUSE_UP`, `MOUSE_WHEEL`, `ROLL_OUT`, `ROLL_OVER`, `clone`, `toString`, `relatedObject`, `localX`, `localY`, `delta`, `buttonDown`, `altKey`, `ctrlKey`, `shiftKey`, `updateAfterEvent`, `stageX`, `stageY`
- [ ] `flash.events::NetStatusEvent` (8): `NET_STATUS`, `info`, `clone`, `toString`
- [ ] `flash.events::PressAndTapGestureEvent` (1): `GESTURE_PRESS_AND_TAP`, `clone`, `toString`
- [ ] `flash.events::ProgressEvent` (4): `PROGRESS`, `SOCKET_DATA`, `bytesLoaded`, `bytesTotal`, `clone`, `toString`
- [ ] `flash.events::SecurityErrorEvent` (13): `SECURITY_ERROR`, `clone`, `toString`
- [ ] `flash.events::SoftKeyboardEvent` (1): `SOFT_KEYBOARD_ACTIVATE`, `SOFT_KEYBOARD_ACTIVATING`, `SOFT_KEYBOARD_DEACTIVATE`, `clone`, `toString`, `relatedObject`
- [ ] `flash.events::TextEvent` (12): `LINK`, `TEXT_INPUT`, `text`, `clone`, `toString`
- [ ] `flash.events::TimerEvent` (14): `TIMER`, `TIMER_COMPLETE`, `clone`, `toString`, `updateAfterEvent`
- [ ] `flash.events::TouchEvent` (1): `TOUCH_BEGIN`, `TOUCH_END`, `TOUCH_MOVE`, `TOUCH_OUT`, `TOUCH_OVER`, `TOUCH_ROLL_OUT`, `TOUCH_ROLL_OVER`, `TOUCH_TAP`, `clone`, `toString`, `updateAfterEvent`, `localX`, `localY`, `relatedObject`, `ctrlKey`, `altKey`, `shiftKey`, `stageX`, `stageY`
- [ ] `flash.events::TransformGestureEvent` (1): `GESTURE_PAN`, `GESTURE_ROTATE`, `GESTURE_SWIPE`, `GESTURE_ZOOM`, `clone`, `toString`, `offsetX`, `offsetY`, `rotation`, `scaleX`, `scaleY`, `velocity`
- [ ] `flash.events::UncaughtErrorEvent` (2): `UNCAUGHT_ERROR`, `clone`, `toString`, `error`

### flash.external

- [ ] `flash.external::ExternalInterface` (10): `available`, `addCallback`, `call`, `objectID`

### flash.filters

- [ ] `flash.filters::BevelFilter` (1): `angle`, `blurX`, `blurY`, `distance`, `knockout`, `quality`, `shadowColor`, `type`, `clone`
- [ ] `flash.filters::BitmapFilter` (3): `clone`
- [ ] `flash.filters::BitmapFilterQuality` (2): `LOW`, `MEDIUM`, `HIGH`
- [ ] `flash.filters::BlurFilter` (4): `blurX`, `blurY`, `quality`, `clone`
- [ ] `flash.filters::ColorMatrixFilter` (12): `matrix`, `clone`
- [ ] `flash.filters::DropShadowFilter` (12): `alpha`, `angle`, `blurX`, `blurY`, `color`, `distance`, `inner`, `knockout`, `quality`, `clone`
- [ ] `flash.filters::GlowFilter` (14): `alpha`, `blurX`, `blurY`, `color`, `inner`, `knockout`, `quality`, `clone`
- [ ] `flash.filters::ShaderFilter` (1): `shader`

### flash.geom

- [ ] `flash.geom::ColorTransform` (12): `redMultiplier`, `greenMultiplier`, `blueMultiplier`, `alphaMultiplier`, `redOffset`, `greenOffset`, `blueOffset`, `alphaOffset`, `color`, `concat`, `toString`
- [ ] `flash.geom::Matrix` (14): `a`, `b`, `c`, `d`, `tx`, `ty`, `clone`, `concat`, `copyFrom`, `createGradientBox`, `identity`, `invert`, `rotate`, `scale`, `toString`, `transformPoint`, `translate`
- [ ] `flash.geom::Matrix3D` (3): `rawData`, `position`, `identity`, `invert`, `append`, `appendTranslation`, `prepend`, `prependTranslation`, `prependScale`, `prependRotation`, `transformVector`, `decompose`, `recompose`, `copyFrom`, `clone`, `interpolate`
- [ ] `flash.geom::PerspectiveProjection` (1): `fieldOfView`, `focalLength`, `projectionCenter`, `toMatrix3D`
- [ ] `flash.geom::Point` (14): `x`, `y`, `length`, `toString`, `add`, `subtract`, `clone`, `copyFrom`, `equals`, `normalize`, `offset`, `distance`, `interpolate`
- [ ] `flash.geom::Rectangle` (15): `x`, `y`, `width`, `height`, `left`, `right`, `top`, `bottom`, `topLeft`, `bottomRight`, `size`, `clone`, `isEmpty`, `setEmpty`, `inflate`, `offset`, `contains`, `containsRect`, `intersection`, `intersects`, `union`, `equals`, `toString`, `copyFrom`
- [ ] `flash.geom::Transform` (2): `colorTransform`, `matrix`, `concatenatedMatrix`, `matrix3D`, `perspectiveProjection`, `getRelativeMatrix3D`
- [ ] `flash.geom::Utils3D` (1): `projectVector`
- [ ] `flash.geom::Vector3D` (3): `distance`, `w`, `x`, `y`, `z`, `length`, `toString`, `add`, `subtract`, `clone`, `copyFrom`, `equals`, `normalize`, `dotProduct`

### flash.media

- [ ] `flash.media::Sound` (15): `bytesLoaded`, `bytesTotal`, `url`, `length`, `play`, `extract`, `close`, `load`
- [ ] `flash.media::SoundChannel` (15): `position`, `soundTransform`, `stop`
- [ ] `flash.media::SoundLoaderContext` (1): `checkPolicyFile`
- [ ] `flash.media::SoundMixer` (9): `soundTransform`, `stopAll`
- [ ] `flash.media::SoundTransform` (15): `volume`, `pan`
- [ ] `flash.media::StageWebView` (1)

### flash.net

- [ ] `flash.net::FileFilter` (11): `description`
- [ ] `flash.net::FileReference` (11): `data`, `name`, `size`, `type`, `browse`, `cancel`, `download`, `load`, `save`
- [ ] `flash.net::LocalConnection` (9): `isSupported`, `close`, `connect`, `send`, `client`, `allowDomain`, `allowInsecureDomain`
- [ ] `flash.net::NetConnection` (1): `connect`, `call`, `close`, `connected`, `uri`, `objectEncoding`, `client`
- [ ] `flash.net::ObjectEncoding` (7): `AMF3`, `DEFAULT`
- [ ] `flash.net::Responder` (1)
- [ ] `flash.net::SharedObject` (15): `getLocal`, `size`, `objectEncoding`, `flush`, `close`, `clear`, `setProperty`, `data`
- [ ] `flash.net::SharedObjectFlushStatus` (7): `FLUSHED`, `PENDING`
- [ ] `flash.net::Socket` (1): `connect`, `close`, `bytesAvailable`, `endian`, `connected`, `objectEncoding`, `flush`, `readBoolean`, `readByte`, `readBytes`, `readDouble`, `readFloat`, `readInt`, `readObject`, `readUnsignedByte`, `readUnsignedInt`, `readUTF`, `readUTFBytes`, `writeByte`, `writeBytes`, `writeDouble`, `writeInt`, `writeObject`, `writeShort`, `writeUnsignedInt`, `writeUTF`, `writeUTFBytes`
- [ ] `flash.net::URLLoader` (14): `data`, `dataFormat`, `bytesLoaded`, `bytesTotal`, `load`, `close`
- [ ] `flash.net::URLLoaderDataFormat` (8): `BINARY`, `VARIABLES`
- [ ] `flash.net::URLRequest` (15): `url`, `method`, `data`, `contentType`, `requestHeaders`, `digest`
- [ ] `flash.net::URLRequestHeader` (8): `name`, `value`
- [ ] `flash.net::URLRequestMethod` (10): `POST`, `GET`, `DELETE`
- [ ] `flash.net::URLVariables` (13): `toString`
- [ ] `flash.net::navigateToURL` (15)
- [ ] `flash.net::registerClassAlias` (2)

### flash.system

- [ ] `flash.system::ApplicationDomain` (3): `currentDomain`, `domainMemory`, `parentDomain`, `getDefinition`, `hasDefinition`
- [ ] `flash.system::Capabilities` (14): `cpuArchitecture`, `hasAccessibility`, `hasIME`, `isDebugger`, `language`, `manufacturer`, `os`, `playerType`, `screenDPI`, `screenResolutionY`, `screenResolutionX`, `serverString`, `touchscreenType`, `version`
- [ ] `flash.system::IME` (12): `isSupported`, `enabled`, `conversionMode`
- [ ] `flash.system::IMEConversionMode` (12): `UNKNOWN`
- [ ] `flash.system::LoaderContext` (2): `applicationDomain`, `checkPolicyFile`, `parameters`, `securityDomain`
- [ ] `flash.system::Security` (14): `sandboxType`, `allowDomain`, `allowInsecureDomain`, `loadPolicyFile`, `REMOTE`
- [ ] `flash.system::SecurityDomain` (1): `currentDomain`
- [ ] `flash.system::System` (6): `gc`, `pauseForGCIfCollectionImminent`, `totalMemory`

### flash.text.engine

- [ ] `flash.text.engine::BreakOpportunity` (1): `ALL`, `ANY`, `AUTO`, `NONE`
- [ ] `flash.text.engine::CFFHinting` (1): `HORIZONTAL_STEM`, `NONE`
- [ ] `flash.text.engine::ContentElement` (1): `GRAPHIC_ELEMENT`, `userData`, `text`, `rawText`, `textBlock`, `textBlockBeginIndex`, `groupElement`, `elementFormat`, `textRotation`
- [ ] `flash.text.engine::DigitCase` (1): `DEFAULT`, `LINING`, `OLD_STYLE`
- [ ] `flash.text.engine::DigitWidth` (1): `DEFAULT`, `PROPORTIONAL`, `TABULAR`
- [ ] `flash.text.engine::EastAsianJustifier` (1): `justificationStyle`, `clone`
- [ ] `flash.text.engine::ElementFormat` (1): `alignmentBaseline`, `alpha`, `baselineShift`, `breakOpportunity`, `color`, `digitCase`, `digitWidth`, `dominantBaseline`, `fontDescription`, `fontSize`, `kerning`, `ligatureLevel`, `locale`, `textRotation`, `trackingLeft`, `trackingRight`, `typographicCase`, `locked`, `clone`, `getFontMetrics`
- [ ] `flash.text.engine::FontDescription` (1): `fontName`, `fontWeight`, `fontPosture`, `fontLookup`, `renderingMode`, `cffHinting`, `locked`, `clone`
- [ ] `flash.text.engine::FontLookup` (1): `DEVICE`, `EMBEDDED_CFF`
- [ ] `flash.text.engine::FontMetrics` (1): `emBox`, `strikethroughOffset`, `strikethroughThickness`, `underlineOffset`, `underlineThickness`, `subscriptOffset`, `subscriptScale`, `superscriptOffset`, `superscriptScale`
- [ ] `flash.text.engine::FontPosture` (1): `ITALIC`, `NORMAL`
- [ ] `flash.text.engine::FontWeight` (1): `BOLD`, `NORMAL`
- [ ] `flash.text.engine::GraphicElement` (1): `elementHeight`, `elementWidth`, `graphic`
- [ ] `flash.text.engine::GroupElement` (1): `getElementAt`, `getElementIndex`, `replaceElements`, `splitTextElement`
- [ ] `flash.text.engine::JustificationStyle` (1): `PRIORITIZE_LEAST_ADJUSTMENT`, `PUSH_IN_KINSOKU`, `PUSH_OUT_ONLY`
- [ ] `flash.text.engine::Kerning` (1): `AUTO`, `OFF`, `ON`
- [ ] `flash.text.engine::LigatureLevel` (1): `COMMON`, `EXOTIC`, `MINIMUM`, `NONE`, `UNCOMMON`
- [ ] `flash.text.engine::LineJustification` (1): `ALL_BUT_LAST`, `ALL_INCLUDING_LAST`, `UNJUSTIFIED`
- [ ] `flash.text.engine::RenderingMode` (1): `CFF`, `NORMAL`
- [ ] `flash.text.engine::SpaceJustifier` (1): `letterSpacing`, `minimumSpacing`, `maximumSpacing`, `optimumSpacing`, `clone`
- [ ] `flash.text.engine::TabAlignment` (1): `CENTER`, `DECIMAL`, `END`, `START`
- [ ] `flash.text.engine::TabStop` (1): `alignment`, `position`, `decimalAlignmentToken`
- [ ] `flash.text.engine::TextBaseline` (1): `ASCENT`, `DESCENT`, `IDEOGRAPHIC_BOTTOM`, `IDEOGRAPHIC_CENTER`, `IDEOGRAPHIC_TOP`, `ROMAN`, `USE_DOMINANT_BASELINE`
- [ ] `flash.text.engine::TextBlock` (1): `userData`, `baselineZero`, `bidiLevel`, `lineRotation`, `tabStops`, `textJustifier`, `content`, `createTextLine`, `recreateTextLine`, `textLineCreationResult`, `firstLine`, `lastLine`, `releaseLines`
- [ ] `flash.text.engine::TextElement` (1): `text`, `replaceText`
- [ ] `flash.text.engine::TextLine` (1): `MAX_LINE_WIDTH`, `userData`, `rawTextLength`, `textBlockBeginIndex`, `specifiedWidth`, `textBlock`, `ascent`, `descent`, `unjustifiedTextWidth`, `textWidth`, `textHeight`, `validity`, `hasGraphicElement`, `atomCount`, `previousLine`, `nextLine`, `getBaselinePosition`, `getAtomIndexAtCharIndex`, `getAtomBidiLevel`, `getAtomBounds`, `getAtomTextBlockBeginIndex`, `getAtomTextBlockEndIndex`, `getAtomTextRotation`, `getAtomWordBoundaryOnLeft`, `flushAtomData`, `contextMenu`, `focusRect`, `tabChildren`, `tabEnabled`, `tabIndex`
- [ ] `flash.text.engine::TextLineCreationResult` (1): `COMPLETE`, `EMERGENCY`
- [ ] `flash.text.engine::TextLineValidity` (1): `INVALID`, `POSSIBLY_INVALID`, `STATIC`, `VALID`
- [ ] `flash.text.engine::TextRotation` (1): `AUTO`, `ROTATE_0`, `ROTATE_180`, `ROTATE_270`, `ROTATE_90`
- [ ] `flash.text.engine::TypographicCase` (1): `CAPS_AND_SMALL_CAPS`, `DEFAULT`, `LOWERCASE`, `SMALL_CAPS`, `UPPERCASE`

### flash.text

- [ ] `flash.text::AntiAliasType` (12): `ADVANCED`, `NORMAL`
- [ ] `flash.text::Font` (8): `enumerateFonts`, `fontName`, `fontStyle`, `fontType`
- [ ] `flash.text::FontType` (1): `EMBEDDED_CFF`, `DEVICE`
- [ ] `flash.text::GridFitType` (11): `NONE`, `PIXEL`, `SUBPIXEL`
- [ ] `flash.text::StyleSheet` (2): `clear`, `getStyle`, `setStyle`, `transform`
- [ ] `flash.text::TextField` (15): `alwaysShowSelection`, `autoSize`, `background`, `backgroundColor`, `border`, `borderColor`, `condenseWhite`, `defaultTextFormat`, `displayAsPassword`, `embedFonts`, `htmlText`, `length`, `maxScrollH`, `maxScrollV`, `maxChars`, `mouseWheelEnabled`, `multiline`, `restrict`, `scrollH`, `scrollV`, `selectable`, `styleSheet`, `text`, `textColor`, `textHeight`, `textWidth`, `type`, `wordWrap`, `antiAliasType`, `gridFitType`, `thickness`, `sharpness`, `numLines`, `caretIndex`, `selectionBeginIndex`, `selectionEndIndex`, `appendText`, `getLineMetrics`, `getTextFormat`, `setTextFormat`, `replaceText`, `setSelection`, `getCharBoundaries`, `getLineIndexOfChar`, `textInteractionMode`
- [ ] `flash.text::TextFieldAutoSize` (3): `NONE`, `LEFT`, `CENTER`, `RIGHT`
- [ ] `flash.text::TextFieldType` (13): `INPUT`, `DYNAMIC`
- [ ] `flash.text::TextFormat` (14): `align`, `blockIndent`, `bold`, `bullet`, `color`, `display`, `font`, `indent`, `italic`, `kerning`, `leading`, `leftMargin`, `letterSpacing`, `rightMargin`, `size`, `tabStops`, `target`, `underline`, `url`
- [ ] `flash.text::TextFormatAlign` (14): `LEFT`, `CENTER`, `RIGHT`, `JUSTIFY`, `START`, `END`
- [ ] `flash.text::TextInteractionMode` (1): `NORMAL`, `SELECTION`
- [ ] `flash.text::TextLineMetrics` (12): `x`, `width`, `height`, `ascent`, `descent`, `leading`
- [ ] `flash.text::TextSnapshot` (1): `getText`

### flash.ui

- [ ] `flash.ui::ContextMenu` (3): `customItems`, `hideBuiltInItems`, `builtInItems`, `clipboardItems`, `clipboardMenu`, `isSupported`
- [ ] `flash.ui::ContextMenuClipboardItems` (1): `clear`, `copy`, `cut`, `paste`, `selectAll`, `clone`
- [ ] `flash.ui::ContextMenuItem` (3): `caption`, `separatorBefore`, `visible`, `clone`
- [ ] `flash.ui::Keyboard` (13): `BACKSPACE`, `TAB`, `ENTER`, `SHIFT`, `CONTROL`, `CAPS_LOCK`, `ESCAPE`, `SPACE`, `PAGE_UP`, `PAGE_DOWN`, `END`, `HOME`, `LEFT`, `UP`, `RIGHT`, `DOWN`, `INSERT`, `DELETE`, `I`, `K`, `M`, `R`, `X`, `Y`, `Z`, `NUMPAD_0`, `NUMPAD_1`, `NUMPAD_2`, `NUMPAD_3`, `NUMPAD_4`, `NUMPAD_5`, `NUMPAD_6`, `NUMPAD_7`, `NUMPAD_8`, `NUMPAD_9`, `NUMPAD_MULTIPLY`, `NUMPAD_ADD`, `NUMPAD_ENTER`, `NUMPAD_SUBTRACT`, `NUMPAD_DECIMAL`, `NUMPAD_DIVIDE`, `F1`, `F2`, `F3`, `F4`, `F5`, `F6`, `F7`, `F8`, `F9`, `F11`, `F12`, `F13`, `F14`, `F15`, `MINUS`, `PERIOD`, `QUOTE`, `SETUP`, `EXIT`, `INPUT`, `RED`, `STOP`, `LAST`, `PAUSE`
- [ ] `flash.ui::Mouse` (11): `hide`, `show`, `cursor`
- [ ] `flash.ui::MouseCursor` (1): `ARROW`, `AUTO`, `BUTTON`, `IBEAM`
- [ ] `flash.ui::Multitouch` (1): `inputMode`
- [ ] `flash.ui::MultitouchInputMode` (1): `NONE`, `TOUCH_POINT`

### flash.utils

- [ ] `flash.utils::ByteArray` (15): `bytesAvailable`, `endian`, `length`, `objectEncoding`, `position`, `clear`, `deflate`, `compress`, `inflate`, `uncompress`, `toString`, `readBoolean`, `readByte`, `readBytes`, `readDouble`, `readFloat`, `readInt`, `readObject`, `readUnsignedByte`, `readUnsignedInt`, `readUTF`, `readUTFBytes`, `writeByte`, `writeBytes`, `writeDouble`, `writeInt`, `writeShort`, `writeUnsignedInt`, `writeUTF`, `writeUTFBytes`, `writeObject`
- [ ] `flash.utils::Dictionary` (14)
- [ ] `flash.utils::Endian` (10): `LITTLE_ENDIAN`
- [ ] `flash.utils::IDataInput` (1)
- [ ] `flash.utils::IDataOutput` (1)
- [ ] `flash.utils::Proxy` (10): `getProperty`, `setProperty`, `nextValue`
- [ ] `flash.utils::Timer` (14): `currentCount`, `delay`, `repeatCount`, `running`, `reset`, `stop`, `start`
- [ ] `flash.utils::describeType` (8)
- [ ] `flash.utils::getDefinitionByName` (14)
- [ ] `flash.utils::getQualifiedClassName` (14)
- [ ] `flash.utils::getQualifiedSuperclassName` (12)
- [ ] `flash.utils::getTimer` (15)
- [ ] `flash.utils::setInterval` (1)
- [ ] `flash.utils::setTimeout` (8)

### flash.xml

- [ ] `flash.xml::XMLNode` (1): `attributes`, `appendChild`, `localName`, `toString`
