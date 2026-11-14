-- RUN: %dhall --check %lang/tests/type-inference/success/simple/access/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}
