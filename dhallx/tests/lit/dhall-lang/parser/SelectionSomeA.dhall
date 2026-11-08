-- RUN: %dhall --parse %lang/tests/parser/success/unit/SelectionSomeA.dhall | FileCheck %s

-- CHECK: {{record\.[{] Some [}]}}
