-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextShowInterpolatedA.dhall | FileCheck %s

-- CHECK: {{\\containing : Text -> Text/show "text \$[{]containing[}] interpolation"}}
