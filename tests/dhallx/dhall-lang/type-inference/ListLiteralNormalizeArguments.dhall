-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ListLiteralNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List Bool}}
