-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordMixedKindsA.dhall | FileCheck %s

-- CHECK: {{[{] x : [{][}], y : Type [}]}}
