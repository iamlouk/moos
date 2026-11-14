-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerClampA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Integer/clamp}}
