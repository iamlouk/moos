-- RUN: %dhall --check %lang/tests/type-inference/success/unit/DoubleShowA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Double -> Text}}
