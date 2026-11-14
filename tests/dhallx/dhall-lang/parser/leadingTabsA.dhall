-- RUN: %dhall --parse %lang/tests/parser/success/leadingTabsA.dhall | FileCheck %s

-- CHECK: {{"}}
-- CHECK-NEXT: {{"}}
