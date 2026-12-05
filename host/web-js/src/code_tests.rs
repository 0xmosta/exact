//! Tests that both exhaustive opcode matches in `code.rs` refuse `CallFn`
//! (LLP 1005 §1; expo/exact#1110 landing 2a).

use super::{function, Scope, TernaryScan, Uses};
use exact_plan::asm::Asm;
use exact_plan::builder::PlanBuilder;
use exact_plan::TypeKind;
use exact_runner::vm::instructions;

#[test]
fn translator_and_ternary_scan_both_refuse_call_fn() {
    let mut b = PlanBuilder::new(exact_kernel::SCHEMA_DIGEST, 1);
    let num = b.primitive(TypeKind::Number);
    let mut leaf = Asm::new();
    leaf.number(1.0);
    let f0 = b.fn_row(0, true, &leaf.finish());

    let mut direct = Asm::new();
    direct.call_fn(f0, 0);
    let direct_code = b.code(direct);
    b.derive("direct", num, direct_code);

    let mut branch_call = Asm::new();
    let else_lbl = branch_call.label();
    let end_lbl = branch_call.label();
    branch_call
        .bool(true)
        .jump_if_false(else_lbl)
        .call_fn(f0, 0)
        .jump(end_lbl)
        .place(else_lbl)
        .number(2.0)
        .place(end_lbl);
    let branch_call_code = b.code(branch_call);
    b.derive("branch_call", num, branch_call_code);

    let mut branch_pure = Asm::new();
    let else_lbl = branch_pure.label();
    let end_lbl = branch_pure.label();
    branch_pure
        .bool(true)
        .jump_if_false(else_lbl)
        .number(1.0)
        .jump(end_lbl)
        .place(else_lbl)
        .number(2.0)
        .place(end_lbl);
    let branch_pure_code = b.code(branch_pure);
    b.derive("branch_pure", num, branch_pure_code);

    let plan = b.finish().unwrap();

    // First exhaustive match (`TernaryScan::expr_arm_drops`): refuses CallFn arm, accepts pure neighbour.
    let call_bytes = plan.shared(branch_call_code);
    let call_ins: Vec<_> = instructions(call_bytes).collect::<Result<_, _>>().unwrap();
    let mut scan_call = TernaryScan::new(&plan, &call_ins, 0, call_ins.len(), call_bytes.len());
    assert!(scan_call.ternary_in(1, call_ins.len()).is_none());

    let pure_bytes = plan.shared(branch_pure_code);
    let pure_ins: Vec<_> = instructions(pure_bytes).collect::<Result<_, _>>().unwrap();
    let mut scan_pure = TernaryScan::new(&plan, &pure_ins, 0, pure_ins.len(), pure_bytes.len());
    assert!(scan_pure.ternary_in(1, pure_ins.len()).is_some());

    // Second exhaustive match (`Translator::range`): refuses CallFn directly and inside a branch.
    let scope = Scope::default();
    let mut uses = Uses::default();
    let err = function(&plan, plan.shared(direct_code), &scope, 0, &mut uses).unwrap_err();
    assert!(err.contains("CallFn"), "{err}");

    let err_branch = function(&plan, call_bytes, &scope, 0, &mut uses).unwrap_err();
    assert!(err_branch.contains("CallFn"), "{err_branch}");
}
