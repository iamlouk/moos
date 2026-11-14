-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextShowInterpolatedA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\containing : Text -> Text/show "text \$[{]containing[}] interpolation"}}
