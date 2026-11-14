-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/FunctionApplicationCaptureA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{True}}
