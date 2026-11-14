-- RUN: %dhall --check %lang/tests/type-inference/success/simple/anonymousFunctionsInTypesA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(HigherOrderType : \(Type -> Type\) -> Type\) -> forall \(x : HigherOrderType \(\\a : Type -> List a\)\) -> HigherOrderType \(\\a : Type -> List a\)}}
