-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/FunctionApplicationCaptureA.dhall | FileCheck %s

-- CHECK: {{True}}
