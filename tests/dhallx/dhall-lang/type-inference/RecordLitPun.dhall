-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordLitPunA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(x : Bool\) -> [{] x : Bool [}]}}
