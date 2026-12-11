module
prelude
public import Expected
import ScalarProof
import Init.Omega

namespace Proof
open Trusted.MirAst Trusted.MirSemantics Anneal.MirWp Anneal.MirTotal Anneal.AiPcc
open Anneal.MirSymExec Anneal.MirSymExec.SymTree Anneal.MirSymExecCall ScalarSpec ScalarProof

private theorem returnsOfRun {body : Body} {args : List Val} {v : Val}
    (h : Runs body 32 args v) : Returns body args v := (run_initial_success h).2

private theorem access (normal estop scopePaused projectPaused disabled : Bool) :
    returnsVal Captured.program 0 [.bool normal, .bool estop, .bool scopePaused, .bool projectPaused, .bool disabled]
      (unsigned .i8 (if normal && !estop && !scopePaused && !projectPaused && !disabled then 1 else 0)) := by
  apply behavior_of_returns (body := Captured.body_0) rfl rfl
  · repeat (refine checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, ?_, ?_⟩ <;>
      first | exact checkVal_bool_iff.mpr ⟨_, rfl⟩ | exact validUnsigned _ _ | skip)
    exact checkArgsMatch_nil_iff.mpr rfl
  · cases normal <;> cases estop <;> cases scopePaused <;> cases projectPaused <;> cases disabled <;>
      apply returnsOfRun <;> rfl

private theorem advance (rejected : Bool) :
    returnsVal Captured.program 1 [.bool rejected] (unsigned .i8 (if rejected then 0 else 1)) := by
  apply behavior_of_returns (body := Captured.body_1) rfl rfl
  · repeat (refine checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, ?_, ?_⟩ <;>
      first | exact checkVal_bool_iff.mpr ⟨_, rfl⟩ | exact validUnsigned _ _ | skip)
    exact checkArgsMatch_nil_iff.mpr rfl
  · cases rejected <;> apply returnsOfRun <;> rfl

private theorem concrete (env : SymEnv) (v : Val) : (SymVal.conc v).eval env = v := rfl

private theorem ceiling (ownerCap unattended : BitVec 8) (attended blackbox : Bool) :
    returnsVal Captured.program 2 [unsigned .i8 ownerCap.toNat, unsigned .i8 unattended.toNat,
      .bool attended, .bool blackbox] (unsigned .i8 (Spec.ceiling ownerCap.toNat unattended.toNat attended blackbox)) := by
  let env : SymEnv := fun i => match i with
    | 0 => unsigned .i8 ownerCap.toNat | 1 => unsigned .i8 unattended.toNat
    | 2 => .bool attended | _ => .bool blackbox
  let own := ByteTerm.arg env 0 ownerCap rfl
  let unt := ByteTerm.arg env 1 unattended rfl
  let two := ByteTerm.lit env 2
  let clamp (v : ByteTerm env) : SymPathTree :=
    let ret := SymPathTree.ret (.scalar v.sym) []
    .splitBool (.var 3) ret (.splitBool (.cmp .gt v.sym two.sym) ret (.ret (.conc (unsigned .i8 2)) []))
  let tree := SymPathTree.splitBool (.var 2)
    (.splitBool (.cmp .lt unt.sym own.sym) (clamp own) (clamp unt)) (clamp own)
  refine returnsOfTree (ks := [.byte, .byte, .flag, .flag]) (body := Captured.body_2)
    rfl rfl env ?_ ?_ (t := tree) rfl ?_
  · change [(SymVal.scalar own.sym).eval env, (SymVal.scalar unt.sym).eval env, .bool attended, .bool blackbox] = _
    simp only [ByteTerm.scalarEval]; rfl
  · repeat (refine checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, ?_, ?_⟩ <;>
      first | exact checkVal_bool_iff.mpr ⟨_, rfl⟩ | exact validUnsigned _ _ | skip)
    exact checkArgsMatch_nil_iff.mpr rfl
  · have ha : (SymBool.var 2).eval env = attended := rfl
    have hb : (SymBool.var 3).eval env = blackbox := rfl
    simp only [tree, clamp, splitHolds, retHolds, ByteTerm.gtEval, ByteTerm.ltEval, ByteTerm.scalarEval,
      ha, hb, concrete]
    cases attended <;> cases blackbox <;> simp [own, unt, two, ByteTerm.arg, ByteTerm.lit, Spec.ceiling]
    all_goals repeat' first | apply And.intro | intro
    all_goals apply congrArg (unsigned .i8) <;> omega

private theorem effective (request shape cap parent : BitVec 8) (owner : Bool) :
    returnsVal Captured.program 3 [unsigned .i8 request.toNat, unsigned .i8 shape.toNat, unsigned .i8 cap.toNat,
      unsigned .i8 parent.toNat, .bool owner]
      (unsigned .i8 (Spec.effective request.toNat shape.toNat cap.toNat parent.toNat owner)) := by
  let env : SymEnv := fun i => match i with
    | 0 => unsigned .i8 request.toNat | 1 => unsigned .i8 shape.toNat | 2 => unsigned .i8 cap.toNat
    | 3 => unsigned .i8 parent.toNat | _ => .bool owner
  let req := ByteTerm.arg env 0 request rfl
  let shp := ByteTerm.arg env 1 shape rfl
  let limit := ByteTerm.arg env 2 cap rfl
  let par := ByteTerm.arg env 3 parent rfl
  let one := ByteTerm.lit env 1
  let grant (v : ByteTerm env) : SymPathTree :=
    let ret := SymPathTree.ret (.scalar v.sym) []
    .splitBool (.var 4) (.splitBool (.cmp .gt v.sym one.sym) ret (.ret (.conc (unsigned .i8 1)) [])) ret
  let inheritCap (v : ByteTerm env) := SymPathTree.splitBool (.cmp .lt v.sym par.sym) (grant par) (grant v)
  let configured (v : ByteTerm env) :=
    SymPathTree.splitBool (.cmp .lt limit.sym v.sym) (inheritCap v) (inheritCap limit)
  let tree := SymPathTree.splitBool (.cmp .lt shp.sym req.sym) (configured req) (configured shp)
  refine returnsOfTree (ks := [.byte, .byte, .byte, .byte, .flag]) (body := Captured.body_3)
    rfl rfl env ?_ ?_ (t := tree) rfl ?_
  · change [(SymVal.scalar req.sym).eval env, (SymVal.scalar shp.sym).eval env,
      (SymVal.scalar limit.sym).eval env, (SymVal.scalar par.sym).eval env, .bool owner] = _
    simp only [ByteTerm.scalarEval]; rfl
  · repeat (refine checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, ?_, ?_⟩ <;>
      first | exact checkVal_bool_iff.mpr ⟨_, rfl⟩ | exact validUnsigned _ _ | skip)
    exact checkArgsMatch_nil_iff.mpr rfl
  · have hg : (SymBool.var 4).eval env = owner := rfl
    simp only [tree, configured, inheritCap, grant, splitHolds, retHolds, ByteTerm.gtEval, ByteTerm.ltEval,
      ByteTerm.scalarEval, hg, concrete]
    cases owner <;> simp [req, shp, limit, par, one, ByteTerm.arg, ByteTerm.lit, Spec.effective]
    all_goals repeat' first | apply And.intro | intro
    all_goals apply congrArg (unsigned .i8) <;> omega

private theorem ceilingMono {a b u v : Nat} {atd btd box box' : Bool}
    (h : a ≤ b) (hu : u ≤ v) (ht : atd = true → btd = true) (hb : box' = true → box = true) :
    Spec.ceiling a u atd box ≤ Spec.ceiling b v btd box' := by
  cases atd <;> cases btd <;> cases box <;> cases box' <;> simp_all [Spec.ceiling] <;> omega

private theorem contract : Spec.contract Captured.program := by
  refine ⟨access, advance, ?_, ?_⟩
  · intro c
    have capBound : c.limit ≤ c.ownerCap.toNat := by
      cases h : c.attended <;> cases k : c.blackbox <;> simp [Spec.Caps.limit, Spec.ceiling, h, k] <;> omega
    have capByte : (BitVec.ofNat 8 c.limit).toNat = c.limit :=
      Nat.mod_eq_of_lt (Nat.lt_of_le_of_lt capBound c.ownerCap.isLt)
    have he := effective c.requested c.shape (BitVec.ofNat 8 c.limit) c.parent c.owner
    rw [capByte] at he
    refine ⟨ceiling _ _ _ _, he, ?_, ?_⟩
    · intro hb
      cases k : c.owner <;> simp [Spec.Caps.level, Spec.effective, Spec.Caps.limit, Spec.ceiling, hb, k] <;> omega
    · intro hg
      simp [Spec.Caps.level, Spec.effective, hg] <;> omega
  · intro a b ⟨hr, hs, hc, hu, hp, ha, hb, hg⟩
    have hl : a.limit ≤ b.limit := ceilingMono hc hu ha hb
    unfold Spec.Caps.level Spec.effective
    cases h1 : a.owner <;> cases h2 : b.owner <;> simp_all <;> omega

public theorem verify : Expected.claim := by
  refine ⟨rfl, rfl, rfl, rfl, rfl, rfl, ?_, contract⟩
  have allBodies : BodiesVerified Captured.program Spec.specs 0 Captured.program.bodies := by
    refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, True.intro⟩
    · exact verifiedInputs [.flag, .flag, .flag, .flag, .flag] rfl rfl rfl rfl rfl
    · exact AutoProve.bodyVerified_of_autoVerifyAcyclic rfl rfl rfl
    · exact verifiedInputs [.byte, .byte, .flag, .flag] rfl rfl rfl rfl rfl
    · exact verifiedInputs [.byte, .byte, .byte, .byte, .flag] rfl rfl rfl rfl rfl
    · exact AutoProve.bodyVerified_of_autoVerifyAcyclic rfl rfl rfl
    · exact verifiedInputs [.byte, .flag, .flag] rfl rfl rfl rfl rfl
    · exact verifiedInputs [.byte, .byte, .flag] rfl rfl rfl rfl rfl
    · exact verifiedInputs [.byte, .byte] rfl rfl rfl rfl rfl
    · exact verifiedInputs [.byte, .byte] rfl rfl rfl rfl rfl
  intro i body found
  have verified := bodiesVerified_getElem allBodies i body found
  rw [Nat.zero_add] at verified
  exact verified

end Proof
