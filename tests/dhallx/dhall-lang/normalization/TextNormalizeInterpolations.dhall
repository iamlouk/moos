-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextNormalizeInterpolationsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Text -> \\y : Text -> "s\$[{]x[}]"}}
