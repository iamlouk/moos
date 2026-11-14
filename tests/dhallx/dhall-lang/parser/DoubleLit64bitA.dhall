-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLit64bitA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{55555555555\.5}}
