-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordMixedKinds2A.dhall | FileCheck %s

-- CHECK: {{[{] x : Kind, y : Type [}]}}
