-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordMergeTwoKindsA.dhall | FileCheck %s

-- CHECK: {{[{] x : Kind, y : Kind [}]}}
