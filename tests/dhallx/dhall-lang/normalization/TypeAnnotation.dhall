-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TypeAnnotationA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> x}}
