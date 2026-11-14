-- RUN: %dhall --check %lang/tests/type-inference/success/unit/TextLiteralWithInterpolationA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Text}}
