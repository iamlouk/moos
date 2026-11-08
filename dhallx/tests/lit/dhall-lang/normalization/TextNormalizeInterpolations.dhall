-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextNormalizeInterpolationsA.dhall | FileCheck %s

-- CHECK: {{\\x : Text -> \\y : Text -> "s\$[{]x[}]"}}
