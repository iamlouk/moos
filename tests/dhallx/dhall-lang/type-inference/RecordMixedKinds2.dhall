-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordMixedKinds2A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : Kind, y : Type [}]}}
