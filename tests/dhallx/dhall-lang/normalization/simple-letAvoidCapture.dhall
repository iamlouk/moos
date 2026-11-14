-- RUN: %dhall --normalize %lang/tests/normalization/success/simple/letAvoidCaptureA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Natural -> \\x : Bool -> x@1}}
