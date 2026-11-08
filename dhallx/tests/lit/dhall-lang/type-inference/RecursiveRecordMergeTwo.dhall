-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordMergeTwoA.dhall | FileCheck %s

-- CHECK: {{[{] x : Bool, y : Bool [}]}}
