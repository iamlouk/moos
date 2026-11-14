-- RUN: %dhall --parse %lang/tests/parser/success/unit/DeBruijnIndexA.dhall | FileCheck %s

-- CHECK: {{x == x}}
