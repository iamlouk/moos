-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextInterpolateA.dhall | FileCheck %s

-- CHECK: {{\\x : Text -> "sb\$[{]x[}]"}}
