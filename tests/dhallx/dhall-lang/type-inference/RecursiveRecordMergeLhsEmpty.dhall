-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordMergeLhsEmptyA.dhall | FileCheck %s

-- CHECK: {{[{] x : Bool [}]}}
