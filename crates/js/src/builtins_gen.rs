//! %GeneratorFunction.prototype% and %GeneratorPrototype% (ECMA-262 27.3, 27.5).
use crate::vm::*;

fn arg(a: &[Value], i: usize) -> Value {
    a.get(i).cloned().unwrap_or(Value::Undefined)
}

fn this_gen(vm: &mut Vm, t: &Value) -> Result<ObjRef, Abrupt> {
    match t {
        Value::Obj(o)
            if matches!(
                vm.heap.get(*o).kind,
                Kind::Generator {
                    async_gen: false,
                    ..
                }
            ) =>
        {
            Ok(*o)
        }
        _ => Err(vm.error(
            "TypeError",
            "Generator method called on incompatible receiver".into(),
        )),
    }
}

pub fn install(vm: &mut Vm) {
    let gfp = vm.intr.generator_function_proto;
    let gp = vm.intr.generator_proto;
    let tag = PKey::Y(vm.wks.to_string_tag.clone());
    let h = vm.heap.get_mut(gfp);
    h.props
        .define(key("prototype"), Value::Obj(gp), CONFIGURABLE);
    h.props
        .define(tag.clone(), js("GeneratorFunction"), CONFIGURABLE);
    let h = vm.heap.get_mut(gp);
    h.props
        .define(key("constructor"), Value::Obj(gfp), CONFIGURABLE);
    h.props.define(tag, js("Generator"), CONFIGURABLE);
    vm.define_native(
        gp,
        "next",
        |vm, t, a| {
            let g = this_gen(vm, &t)?;
            vm.generator_resume(g, arg(a, 0), 0)
        },
        1,
    );
    vm.define_native(
        gp,
        "return",
        |vm, t, a| {
            let g = this_gen(vm, &t)?;
            vm.generator_resume(g, arg(a, 0), 2)
        },
        1,
    );
    vm.define_native(
        gp,
        "throw",
        |vm, t, a| {
            let g = this_gen(vm, &t)?;
            vm.generator_resume(g, arg(a, 0), 1)
        },
        1,
    );
}
