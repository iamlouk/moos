-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextInterpolateA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Text -> "sb\$[{]x[}]"}}
