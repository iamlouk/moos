-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordMixedKindsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : [{][}], y : Type [}]}}
