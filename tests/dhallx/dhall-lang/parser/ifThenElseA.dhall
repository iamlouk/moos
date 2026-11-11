-- RUN: %dhall --parse %lang/tests/parser/success/unit/ifThenElseA.dhall | FileCheck %s

-- CHECK: {{if True then 1 else 2}}
