-- RUN: %dhall --parse %lang/tests/parser/success/unit/DeBruijnIndexA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{x == x}}
