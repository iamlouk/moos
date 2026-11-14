-- RUN: %dhall --parse %lang/tests/parser/success/unit/SelectionSomeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{record\.[{] Some [}]}}
