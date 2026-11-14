-- RUN: %dhall --check %lang/tests/alpha-normalization/success/regression/preludeBoolFoldA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall b : Bool -> forall bool : Type -> forall true : bool -> forall false : bool -> bool}}
