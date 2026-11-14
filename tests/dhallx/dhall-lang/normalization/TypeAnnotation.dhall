-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TypeAnnotationA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> x}}
