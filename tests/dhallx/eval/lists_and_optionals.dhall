-- RUN: %dhall %s | FileCheck %s

{ items = [1, 2, 3] # [4], maybe = Some "yes", none = None Natural, nested = { deep = True } }
-- CHECK: items:
-- CHECK-NEXT: - 1
-- CHECK-NEXT: - 2
-- CHECK-NEXT: - 3
-- CHECK-NEXT: - 4
-- CHECK-NEXT: maybe: yes
-- CHECK-NEXT: nested:
-- CHECK-NEXT:   deep: true
-- CHECK-NEXT: none: null
