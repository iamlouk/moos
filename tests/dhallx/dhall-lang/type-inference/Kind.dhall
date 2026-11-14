-- RUN: %dhall --check %lang/tests/type-inference/success/unit/KindA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Sort}}
