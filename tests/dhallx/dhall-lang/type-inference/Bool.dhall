-- RUN: %dhall --check %lang/tests/type-inference/success/unit/BoolA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
