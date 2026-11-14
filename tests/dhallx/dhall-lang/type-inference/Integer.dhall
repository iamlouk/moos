-- RUN: %dhall --check %lang/tests/type-inference/success/unit/IntegerA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
