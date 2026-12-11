module
prelude
public import ScalarSpec
public import Anneal.InitLemmas
public import Anneal.AiPcc.MirPcc
public import Anneal.MirSymExec.SymTree
public import Anneal.MirWp
import Init.Omega

@[expose] public section
namespace ScalarProof
open ScalarSpec Anneal.InitLemmas Trusted.MirAst Trusted.MirSemantics Anneal.MirWp
open Anneal.MirTotal Anneal.PureLift.BvLin Anneal.MirSymExec Anneal.MirSymExec.SymTree Anneal.MirSymExecCall Anneal.AiPcc

theorem validUnsigned (w : IntWidth) (x : BitVec w.bitWidth) :
    checkVal (unsigned w x.toNat) (.int w false) = true :=
  checkVal_scalar_of_toNat_lt (by
    rw [bv_toNat_ofNat]
    exact Nat.lt_of_le_of_lt (Nat.mod_le _ _) (by cases w <;> exact x.isLt))

theorem varBits {env : SymEnv} {i : Nat} (w : IntWidth) (x : BitVec w.bitWidth)
    (h : env i = unsigned w x.toNat) :
    (SymScalar.var i w false).eval env = ⟨w, false, BitVec.ofNat 128 x.toNat⟩ := by
  dsimp only [SymScalar.eval]
  rw [h]
  dsimp only [unsigned]
  rw [truncateBitsComp_bitVec_of_lt x (by cases w <;> decide)]

private theorem decode {w : IntWidth} {n : Nat} (h : n < intWidthModulus w) :
    decodeScalar ⟨w, false, BitVec.ofNat 128 n⟩ = Int.ofNat n := by
  have hb : (BitVec.ofNat 128 n).toNat = n :=
    bv_toNat_ofNat_of_lt (Nat.lt_of_lt_of_le h (by cases w <;> decide))
  rw [decodeScalar_unsigned_of_lt (by rw [hb]; exact h), hb]

theorem comparisons {env : SymEnv} {a b : SymScalar} {w : IntWidth} {x y : Nat}
    (ha : a.eval env = ⟨w, false, BitVec.ofNat 128 x⟩)
    (hb : b.eval env = ⟨w, false, BitVec.ofNat 128 y⟩)
    (hx : x < intWidthModulus w) (hy : y < intWidthModulus w) :
    ((SymBool.cmp .eq a b).eval env = decide (x = y)) ∧
    ((SymBool.cmp .lt a b).eval env = decide (x < y)) ∧
    ((SymBool.cmp .gt a b).eval env = decide (y < x)) := by
  have h := evalBinOp_cmp_eq w false (BitVec.ofNat 128 x) (BitVec.ofNat 128 y)
  rw [decode hx, decode hy] at h
  dsimp only [SymBool.eval]
  simp only [ha, hb, evalBinOpComp_eq, h.1, h.2.2.1, h.2.2.2.2.1]
  refine ⟨?_, ?_, ?_⟩
  · cases Nat.decEq x y with
    | isTrue h => subst h; simp
    | isFalse h => simp [h]; omega
  · exact decide_eq_decide.mpr (int_ofNat_lt_iff x y)
  · exact decide_eq_decide.mpr (int_ofNat_lt_iff y x)

theorem evalAnd {env : SymEnv} (a b : SymBool) :
    (SymBool.bin .bitAnd a b).eval env = (a.eval env && b.eval env) := by
  dsimp only [SymBool.eval]
  rw [evalBinOpComp_eq]
  rfl

theorem evalNot {env : SymEnv} (a : SymBool) :
    (SymBool.not a).eval env = !(a.eval env) := rfl

noncomputable def pathsReturn (env : SymEnv) (v : Val) : List SymProgLeaf → Prop
  | [] => True
  | lf :: ls => (lf.conds = [] ∧ (lf.pathCond.eval env = true → lf.retVal.eval env = v)) ∧
      pathsReturn env v ls

private theorem pathMember {env : SymEnv} {v : Val} {lf : SymProgLeaf} :
    ∀ {ls}, pathsReturn env v ls → lf ∈ ls →
      lf.conds = [] ∧ (lf.pathCond.eval env = true → lf.retVal.eval env = v)
  | [], _, h => by cases h
  | _ :: _, ok, h => by
    cases h with
    | head _ => exact ok.1
    | tail _ h => exact pathMember ok.2 h

theorem returnsOfPaths {p : Program} {i : DefId} {body : Body} {args : List Val}
    {sym : List SymVal} {paths : List SymProgLeaf} {v : Val}
    (found : Trusted.MirSemantics.getElem? p.bodies i = some body)
    (adm : BodyStaticAdmitted p body = true) (env : SymEnv)
    (mapped : sym.map (SymVal.eval env) = args) (valid : ValidEntryArgs body args)
    (run : symProgRunPaths (entryProgForBody p i) 40 (symProgEntry i body sym) false = some paths)
    (ok : pathsReturn env v paths) : returnsVal p i args v := by
  have hv : ValidEntryArgs body (sym.map (SymVal.eval env)) := by rw [mapped]; exact valid
  have hc : ∀ lf, lf ∈ paths → lf.pathCond.eval env = true → condsHold env lf.conds = true := by
    intro lf hm _
    rw [(pathMember ok hm).1]
    rfl
  let ⟨_, _, lf, hm, he, hb⟩ := symProgRunPaths_entry_behavior found adm env hv run hc
  rw [mapped, (pathMember ok hm).2 he] at hb
  exact hb

noncomputable def narrowArgs : List SymVal :=
  [.scalar (.var 0 .i8 false), .scalar (.var 1 .i8 false), .bool (.var 2)]

noncomputable def narrowPaths : List SymProgLeaf :=
  let parent := SymScalar.var 0 .i8 false
  let request := SymScalar.var 1 .i8 false
  let one := SymScalar.lit ⟨.i8, false, BitVec.ofNat 128 1⟩
  let smaller := SymBool.cmp .lt request parent
  let owner := SymBool.var 2
  let branch (pc : SymBool) (level : SymScalar) : List SymProgLeaf :=
    let supervised := SymBool.cmp .gt level one
    let limited := SymBool.bin .bitAnd pc (.not owner)
    [⟨.bin .bitAnd limited (.not supervised), .scalar level, []⟩,
     ⟨.bin .bitAnd limited supervised, .scalar one, []⟩,
     ⟨.bin .bitAnd pc owner, .scalar level, []⟩]
  branch (.not smaller) parent ++ branch smaller request

theorem narrowing {p : Program} {i : DefId} {body : Body}
    (found : Trusted.MirSemantics.getElem? p.bodies i = some body)
    (adm : BodyStaticAdmitted p body = true)
    (valid : ∀ (x y : BitVec 8) (o : Bool),
      ValidEntryArgs body [unsigned .i8 x.toNat, unsigned .i8 y.toNat, .bool o])
    (run : symProgRunPaths (entryProgForBody p i) 40 (symProgEntry i body narrowArgs) false =
      some narrowPaths) : narrows p i := by
  intro x y o
  let env : SymEnv := fun i => match i with
    | 0 => unsigned .i8 x.toNat | 1 => unsigned .i8 y.toNat | _ => .bool o
  have vx := varBits (env := env) (i := 0) .i8 x rfl
  have vy := varBits (env := env) (i := 1) .i8 y rfl
  have vo : (SymBool.var 2).eval env = o := rfl
  have one : (SymScalar.lit ⟨.i8, false, BitVec.ofNat 128 1⟩).eval env =
      ⟨.i8, false, BitVec.ofNat 128 1⟩ := rfl
  have hlt := (comparisons vy vx y.isLt x.isLt).2.1
  change _ = decide (y.toNat < x.toNat) at hlt
  have hx := (comparisons vx one x.isLt (by decide)).2.2
  change _ = decide (1 < x.toNat) at hx
  have hy := (comparisons vy one y.isLt (by decide)).2.2
  change _ = decide (1 < y.toNat) at hy
  refine ⟨returnsOfPaths found adm env (sym := narrowArgs) ?_ (valid x y o) run ?_, ?_⟩
  · change [Val.scalar ((SymScalar.var 0 .i8 false).eval env),
            .scalar ((SymScalar.var 1 .i8 false).eval env), .bool o] = _
    rw [vx, vy]; rfl
  · simp only [narrowPaths, List.cons_append, List.nil_append, pathsReturn,
      evalAnd, evalNot, vo, hlt, hx, hy, SymVal.eval, vx, vy, one, true_and, and_true]
    refine ⟨?_, ?_, ?_, ?_, ?_, ?_⟩ <;> intro pc
    all_goals change unsigned .i8 _ = unsigned .i8 (rank x y o)
    all_goals apply congrArg (unsigned .i8)
    all_goals first | change x.toNat = _ | change y.toNat = _ | change 1 = _
    all_goals change _ = rank x y o
    all_goals cases o <;> simp [rank, Bool.and_eq_true] at pc ⊢ <;> omega
  · cases o with
    | false =>
      exact ⟨by change min (min x.toNat y.toNat) 1 ≤ x.toNat; omega,
        fun _ => by change min (min x.toNat y.toNat) 1 ≤ 1; omega⟩
    | true => exact ⟨by change min x.toNat y.toNat ≤ x.toNat; omega, fun h => by cases h⟩

inductive InputKind where | flag | byte

def InputKind.ty : InputKind → MirTy
  | .flag => .bool
  | .byte => .int .i8 false

noncomputable def InputKind.sym (k : InputKind) (i : Nat) : SymVal :=
  match k with
  | .flag => .bool (.var i)
  | .byte => .scalar (.var i .i8 false)

private theorem evalInput (k : InputKind) (env : SymEnv) (i : Nat) (v : Val)
    (atIndex : env i = v) (valid : checkVal v k.ty = true) :
    (k.sym i).eval env = v := by
  cases k with
  | flag =>
    let ⟨b, hb⟩ := checkVal_bool_iff.mp valid
    dsimp only [InputKind.sym, SymVal.eval, SymBool.eval]
    rw [atIndex, hb]
  | byte =>
    let ⟨bits, hb, ht⟩ := checkVal_int_iff.mp valid
    dsimp only [InputKind.sym, SymVal.eval, SymScalar.eval]
    rw [atIndex, hb]
    dsimp only
    rw [truncateBitsComp_eq, ht]

noncomputable def template : List InputKind → Nat → List SymVal
  | [], _ => []
  | k :: ks, i => k.sym i :: template ks (i + 1)

private theorem mapTemplate {args : List Val} {env : SymEnv} {i : Nat} {ks : List InputKind}
    (valid : checkArgsMatch args (ks.map InputKind.ty) = true)
    (lookup : ∀ n v, args[n]? = some v → env (i + n) = v) :
    (template ks i).map (SymVal.eval env) = args := by
  induction ks generalizing i args with
  | nil => exact (checkArgsMatch_nil_iff.mp valid).symm
  | cons k ks ih =>
    let ⟨v, vs, eq, hv, hvs⟩ := checkArgsMatch_cons_iff.mp valid
    subst args
    have atHead : env i = v := lookup 0 v rfl
    simp only [template, List.map_cons, evalInput k env i v atHead hv, List.cons.injEq, true_and]
    apply ih hvs
    intro n w h
    simpa only [Nat.add_assoc, Nat.add_comm 1 n] using lookup (n + 1) w h

def safeTree : SymPathTree → Bool
  | .ret _ [] => true
  | .splitBool _ l r => safeTree l && safeTree r
  | _ => false

private theorem safeTreeHolds {t : SymPathTree} {p : Program} {env : SymEnv}
    (h : safeTree t = true) : SymTreeHolds p env (fun _ => True) t := by
  induction t with
  | ret v cs => cases cs <;> simp_all [safeTree, SymTreeHolds, condsHold]
  | splitBool c l r il ir =>
    have both : safeTree l = true ∧ safeTree r = true := by simpa [safeTree] using h
    exact ⟨fun _ => il both.1, fun _ => ir both.2⟩
  | _ => contradiction

theorem verifiedInputs {p : Program} {i : DefId} {body : Body} (ks : List InputKind)
    (found : Trusted.MirSemantics.getElem? p.bodies i = some body)
    (adm : BodyStaticAdmitted p body = true)
    (types : (body.locals.drop 1).take body.argumentCount = ks.map InputKind.ty)
    {t : SymPathTree}
    (run : symProgExecTree (entryProgForBody p i) [] 160 (symProgEntry i body (template ks 0)) = some t)
    (safe : safeTree t = true) : BodyVerified p i body (fun _ => True) := by
  apply bodyVerified_of_symProgExecTree found adm run
  intro args valid _
  let env : SymEnv := fun n => (args[n]?).getD (.bool false)
  unfold ValidEntryArgs at valid
  rw [types] at valid
  refine ⟨env, mapTemplate valid ?_, safeTreeHolds safe⟩
  intro n v h
  simp [env, h]

theorem returnsOfTree {p : Program} {i : DefId} {body : Body} {args : List Val}
    {ks : List InputKind} {t : SymPathTree} {v : Val}
    (found : Trusted.MirSemantics.getElem? p.bodies i = some body)
    (adm : BodyStaticAdmitted p body = true) (env : SymEnv)
    (mapped : (template ks 0).map (SymVal.eval env) = args) (valid : ValidEntryArgs body args)
    (run : symProgExecTree (entryProgForBody p i) [] 160 (symProgEntry i body (template ks 0)) = some t)
    (holds : SymTreeHolds (entryProgForBody p i) env (fun ret => ret = v) t) :
    returnsVal p i args v := by
  rw [← mapped] at valid ⊢
  exact (symProgExecTree_entry_eq_behavior found adm env valid run holds).2.1

theorem splitHolds {p : Program} {env : SymEnv} {post : Val → Prop} {c : SymBool} {l r : SymPathTree} :
    SymTreeHolds p env post (.splitBool c l r) ↔
      (c.eval env = false → SymTreeHolds p env post l) ∧
      (c.eval env = true → SymTreeHolds p env post r) := Iff.rfl

theorem retHolds {p : Program} {env : SymEnv} {post : Val → Prop} {v : SymVal} :
    SymTreeHolds p env post (.ret v []) ↔ post (v.eval env) := ⟨And.right, fun h => ⟨rfl, h⟩⟩

structure ByteTerm (env : SymEnv) where
  sym : SymScalar
  n : Nat
  bound : n < 256
  value : sym.eval env = ⟨.i8, false, BitVec.ofNat 128 n⟩

namespace ByteTerm
noncomputable def arg (env : SymEnv) (i : Nat) (x : BitVec 8) (h : env i = unsigned .i8 x.toNat) :
    ByteTerm env := ⟨.var i .i8 false, x.toNat, x.isLt, varBits .i8 x h⟩

noncomputable def lit (env : SymEnv) (x : BitVec 8) : ByteTerm env :=
  ⟨.lit ⟨.i8, false, BitVec.ofNat 128 x.toNat⟩, x.toNat, x.isLt, by
    dsimp only [SymScalar.eval]
    rw [truncateBitsComp_bitVec_of_lt x (by decide)]⟩

theorem ltEval {env : SymEnv} (a b : ByteTerm env) :
    (SymBool.cmp .lt a.sym b.sym).eval env = decide (a.n < b.n) :=
  (comparisons a.value b.value a.bound b.bound).2.1

theorem gtEval {env : SymEnv} (a b : ByteTerm env) :
    (SymBool.cmp .gt a.sym b.sym).eval env = decide (b.n < a.n) :=
  (comparisons a.value b.value a.bound b.bound).2.2

theorem eqEval {env : SymEnv} (a b : ByteTerm env) :
    (SymBool.cmp .eq a.sym b.sym).eval env = decide (a.n = b.n) :=
  (comparisons a.value b.value a.bound b.bound).1

theorem scalarEval {env : SymEnv} (a : ByteTerm env) :
    (SymVal.scalar a.sym).eval env = unsigned .i8 a.n := congrArg Val.scalar a.value

end ByteTerm

end ScalarProof
end
