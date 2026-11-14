-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ListLiteralOneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List Bool}}
