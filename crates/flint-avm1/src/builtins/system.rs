//! System: capabilities, security, setClipboard, showSettings,
//! useCodepage.

use crate::builtins::{arg, global, undef};
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res};

fn set_clipboard(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let s = avm.to_string(h, &arg(args, 0))?;
    h.set_clipboard(&s);
    Ok(Value::Undefined)
}

pub fn init(avm: &mut Avm1) {
    let sys = avm.new_object();
    let caps = avm.new_object();
    let strs = [
        ("version", "WIN 32,0,0,0"),
        ("playerType", "PlugIn"),
        ("os", "Windows"),
        ("manufacturer", "Macromedia Windows"),
        ("language", "en"),
        ("screenColor", "color"),
        ("serverString", ""),
    ];
    for (k, v) in strs {
        avm.define(caps, k, Value::str(v), 0);
    }
    let nums = [("screenResolutionX", 1920.0), ("screenResolutionY", 1080.0), ("screenDPI", 72.0), ("pixelAspectRatio", 1.0)];
    for (k, v) in nums {
        avm.define(caps, k, Value::Number(v), 0);
    }
    let bools = [
        ("hasAudio", true),
        ("hasMP3", true),
        ("hasAudioEncoder", false),
        ("hasVideoEncoder", false),
        ("hasEmbeddedVideo", true),
        ("hasPrinting", false),
        ("hasScreenBroadcast", false),
        ("hasScreenPlayback", false),
        ("hasStreamingAudio", true),
        ("hasStreamingVideo", false),
        ("isDebugger", false),
        ("localFileReadDisable", true),
        ("avHardwareDisable", true),
        ("hasAccessibility", false),
        ("windowlessDisable", false),
    ];
    for (k, v) in bools {
        avm.define(caps, k, Value::Bool(v), 0);
    }
    avm.define(sys, "capabilities", Value::Object(caps), 0);
    let sec = avm.new_object();
    for n in ["allowDomain", "allowInsecureDomain", "loadPolicyFile"] {
        avm.define_fn(sec, n, undef);
    }
    avm.define(sys, "security", Value::Object(sec), 0);
    avm.define(sys, "useCodepage", Value::Bool(false), 0);
    avm.define(sys, "exactSettings", Value::Bool(true), 0);
    avm.define_fn(sys, "setClipboard", set_clipboard);
    avm.define_fn(sys, "showSettings", undef);
    global(avm, "System", Value::Object(sys));
}
