-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/BareInterpolationA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Text -> x}}
