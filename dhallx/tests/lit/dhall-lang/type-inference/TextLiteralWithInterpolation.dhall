-- RUN: %dhall --check %lang/tests/type-inference/success/unit/TextLiteralWithInterpolationA.dhall | FileCheck %s

-- CHECK: {{Text}}
