-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IfTrivialA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> x}}
