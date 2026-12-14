# FINAL EXAM PAPER

- **University:** EIU — TRƯỜNG ĐẠI HỌC QUỐC TẾ MIỀN ĐÔNG / EASTERN INTERNATIONAL UNIVERSITY
- **Quarter:** 4 - Academic year: 2025 – 2026
- **School:** School of Computing and Information Technology
- **Course code:** CSE 203
- **Exam code:** 01
- **Course name:** Object-Oriented Development
- **Duration:** 120'
- **Type of Exam:** Practice on Computer/Open book
- **Maximum mark:** 100

**Instructions:**
- Non-programming calculator: Yes ☐ | No ☒
- This paper consists of 1 section carrying 100 marks.
- You will submit your work on Moodle following description at the end of this exam.

---

## Practical Problem: Build a Simple Tea Shop Management Module

You are tasked with building a small module named `Cart` for **Tea Shop** that allows the shop to manage its product of teas and track orders.

Your solution must demonstrate a good understanding of:
- Classes and Objects
- Class relationships: Composition, Aggregation, Inheritance, Dependency, Realization, etc...
- Association classes
- Encapsulation and proper object design
- SOLID principles
- Builder and Factory Method design patterns

### Functional Requirements

You must implement the following classes in Java code:
1. `Cart` class (aggregated by `OrderedItem` class)
2. `OrderedItem` class (aggregated by `Tea` interface)
3. `Tax` class (used in `OrderedItem` class)
4. `TeaCategory` enumeration
5. `Tea` interface
6. `SpecialDinhTea` class
7. `PremiumLotusTea` class
8. `GrapefruitTea` class
9. `TeaFactory` class
10. `SpecialDinhTeaFactory` class
11. `GrapefruitTeaFactory` class
12. `PremiumLotusTeaFactory` class
13. `PremiumMocCauTea` class
14. `PremiumMocCauTeaFactory` class

---

## Module Class Diagram (Page 2/6)

```mermaid
classDiagram
    class CartBuilder {
        <<static>>
        -orderedItems: List~OrderedItem~
        +CartBuilder()
        +add(orderedItem: OrderedItem) CartBuilder
        +build() Cart
    }

    class Cart {
        -orderedItems: List~OrderedItem~
        -Cart(builder: CartBuilder)
        -validate(orderedItem: OrderedItem)$ boolean
        +printOrderedItems() void
        +getTotalPriceAfterTax() double
    }

    class Tax {
        +TEA: double$
    }

    class OrderedItem {
        -tea: Tea
        -weight: double
        +OrderedItem(teaFactory: TeaFactory, weight: double)
        +getTea() Tea
        +getWeight() double
        +addWeight(additionalWeight: double) void
        +getPriceAfterTax() double
        +toString() String
        +equals(itemObject: Object) boolean
        +equals(orderedItem: OrderedItem) boolean
    }

    class TeaCategory {
        <<enumeration>>
        GREEN_TEA
        SCENTED_TEA
    }

    class Tea {
        <<interface>>
        +getName()* String
        +getPrice()* double
        +getCategory()* TeaCategory
        +equals(tea: Tea) boolean
    }

    class PremiumMocCauTea {
        +getName() String
        +getCategory() TeaCategory
        +getPrice() double
    }

    class SpecialDinhTea {
        +getName() String
        +getCategory() TeaCategory
        +getPrice() double
    }

    class PremiumLotusTea {
        +getName() String
        +getCategory() TeaCategory
        +getPrice() double
    }

    class GrapefruitTea {
        +getName() String
        +getCategory() TeaCategory
        +getPrice() double
    }

    class TeaFactory {
        <<interface>>
        +createTea()* Tea
    }

    class PremiumMocCauTeaFactory {
        +createTea() Tea
    }

    class SpecialDinhTeaFactory {
        +createTea() Tea
    }

    class PremiumLotusTeaFactory {
        +createTea() Tea
    }

    class GrapefruitTeaFactory {
        +createTea() Tea
    }

    Cart +-- CartBuilder : static nested
    Cart o--> OrderedItem
    OrderedItem --> Tax : uses
    OrderedItem *-- Tea
    PremiumMocCauTea --> TeaCategory : uses

    Tea <|.. PremiumMocCauTea : implements
    Tea <|.. SpecialDinhTea : implements
    Tea <|.. PremiumLotusTea : implements
    Tea <|.. GrapefruitTea : implements

    PremiumMocCauTeaFactory ..> PremiumMocCauTea : creates
    SpecialDinhTeaFactory ..> SpecialDinhTea : creates
    PremiumLotusTeaFactory ..> PremiumLotusTea : creates
    GrapefruitTeaFactory ..> GrapefruitTea : creates

    TeaFactory <|.. PremiumMocCauTeaFactory : implements
    TeaFactory <|.. SpecialDinhTeaFactory : implements
    TeaFactory <|.. PremiumLotusTeaFactory : implements
    TeaFactory <|.. GrapefruitTeaFactory : implements
```

### Structured Class & Relationship Summary

1. `<<static>> CartBuilder` (nested inner class of `Cart`, connected via solid line with `⊕` on `Cart`):
   - Fields:
     - `- orderedItems: List<OrderedItem>`
   - Methods:
     - `+ CartBuilder()`
     - `+ add(orderedItem: OrderedItem): CartBuilder`
     - `+ build(): Cart`

2. `Cart`:
   - Fields:
     - `- orderedItems: List<OrderedItem>`
   - Methods:
     - `- Cart(builder: CartBuilder)`
     - `- validate(orderedItem: OrderedItem): boolean` *(static)*
     - `+ printOrderedItems(): void`
     - `+ getTotalPriceAfterTax(): double`

3. `Tax`:
   - Fields:
     - `+ TEA: double` *(static)*

4. `OrderedItem`:
   - Fields:
     - `- tea: Tea`
     - `- weight: double`
   - Methods:
     - `+ OrderedItem(teaFactory: TeaFactory, weight: double)`
     - `+ getTea(): Tea`
     - `+ getWeight(): double`
     - `+ addWeight(additionalWeight: double): void`
     - `+ getPriceAfterTax(): double`
     - `+ toString(): String`
     - `+ equals(itemObject: Object): boolean`
     - `+ equals(orderedItem: OrderedItem): boolean`

5. `<<enumeration>> TeaCategory`:
   - Literals: `GREEN_TEA`, `SCENTED_TEA`

6. `<<interface>> Tea`:
   - Methods:
     - `+ getName(): String` *(abstract)*
     - `+ getPrice(): double` *(abstract)*
     - `+ getCategory(): TeaCategory` *(abstract)*
     - `+ equals(tea: Tea): boolean` *(default method)*

7. Concrete `Tea` classes (`PremiumMocCauTea`, `SpecialDinhTea`, `PremiumLotusTea`, `GrapefruitTea`):
   - Methods in each:
     - `+ getName(): String`
     - `+ getCategory(): TeaCategory`
     - `+ getPrice(): double`

8. `<<interface>> TeaFactory`:
   - Methods:
     - `+ createTea(): Tea` *(abstract)*

9. Concrete `TeaFactory` classes (`PremiumMocCauTeaFactory`, `SpecialDinhTeaFactory`, `PremiumLotusTeaFactory`, `GrapefruitTeaFactory`):
   - Method in each:
     - `+ createTea(): Tea`

10. UML Relationships shown in the diagram:
    - `Cart` ⊕—— `CartBuilder` (static nested inner class of `Cart`)
    - `Cart` ◇——> `OrderedItem` (aggregation: hollow diamond at `Cart`, arrow to `OrderedItem`)
    - `OrderedItem` ——`uses`——> `Tax` (solid line with arrow labeled `uses` from `OrderedItem` to `Tax`)
    - `OrderedItem` ◆—— `Tea` (composition diamond drawn at `OrderedItem` connecting to `Tea`)
    - `PremiumMocCauTea` ——`uses`——> `TeaCategory` (arrow labeled `uses` pointing up to `TeaCategory`)
    - `PremiumMocCauTea`, `SpecialDinhTea`, `PremiumLotusTea`, `GrapefruitTea` ..`implements`..▷ `Tea` (dashed realization arrows to `Tea`)
    - `PremiumMocCauTeaFactory` —`creates`—▷ `PremiumMocCauTea`
    - `SpecialDinhTeaFactory` —`creates`—▷ `SpecialDinhTea`
    - `PremiumLotusTeaFactory` —`creates`—▷ `PremiumLotusTea`
    - `GrapefruitTeaFactory` —`creates`—▷ `GrapefruitTea`
    - `PremiumMocCauTeaFactory`, `SpecialDinhTeaFactory`, `PremiumLotusTeaFactory`, `GrapefruitTeaFactory` ..`implements`..▷ `TeaFactory` (dashed realization arrows to `TeaFactory`)

---

## Function Specification (Pages 3–5)

### 1. TeaCategory enumeration
This class is used to store constant values as enum:
- (1) `GREEN_TEA`
- (2) `SCENTED_TEA`

### 2. Tax class
This class is used to store constant values:
- Property `TEA`: `double = 0.1`

### 3. Tea interface
This interface has abstract methods manipulating data which are `getName()`, `getPrice()`, `getCategory()`.
Besides, `equals(Tea)` method is implemented in this interface:
- If `tea` parameter is `null`, return `false`.
- If `name` and `price` property values of `tea` parameter are equal to property values of current object, return `true`.
- Otherwise, return `false`.

### 4. OrderedItem class

#### 4.1. Constructor
The constructor takes 2 parameters and assigns these parameters to appropriated field. For `tea` field, assign returned value from `teaFactory.createTea()`.

#### 4.2. getPriceAfterTax() method
The method returns the price after tax of current item which is calculated as below formula:

> `item price = tea price after tax * weight`

#### 4.3. Overridden toString() method
The method returns a `String` value as following syntax:

> `<tea name> with <weight> kg costs <item price> VND`

#### 4.4. equals(OrderedItem) method
The method returns comparing result of current object with `orderedItem` parameter:
- If `orderedItem` parameter is `null`, return `false`.
- If `tea` property of `orderedItem` parameter is equal to `tea` property of current object, return `true`.
- Otherwise, return `false`.

#### 4.5. equals(Object) method
The method returns comparing result of current object with `itemObject` parameter:
- If `itemObject` parameter is `null` or the parameter is not an instance of `OrderedItem`, return `false`.
- Return comparing result of `tea` property of the parameter with current `tea` property.

### 5. Cart class

#### 5.1. Constructor
Assign `orderedItems` property of `builder` parameter to `orderedItems` property of `Cart`.

#### 5.2. validate(OrderedItem) static method
The method returns validating result:
- If `orderedItem` parameter is `null` or `tea` property of the parameter is `null` or `weight` property of the property is less than `0`, return `false`.
- Otherwise, return `true`.

#### 5.3. getTotalPriceAfterTax() method
This method calculates to price after tax of all ordered item and then returns that total price.

#### 5.4. printOrderedItems() method
This method prints all element of `orderedItems` property.

### 6. CartBuilder inner class

#### 6.1. add(OrderedItem) method
- If validation result of `orderedItem` parameter is `false`, do not add.
- If `orderedItems` property contains item having `tea` as same as `tea` property of the parameter, add `weight` property of the parameter to `weight` property of corresponding ordered item.
- Otherwise, add as new `OrderedItem`.

#### 6.2. build() method
Return a `Cart` object created from the current builder.

### 7. Concrete Factory Classes: `PremiumMocCauTeaFactory`, `SpecialDinhTeaFactory`, `GrapefruitTeaFactory`, `PremiumLotusTeaFactory`
These concrete factory classes create corresponding `Tea` object for each factory.

| Factory Class | Product Class |
| --- | --- |
| `PremiumMocCauTeaFactory` | `PremiumMocCauTea` |
| `SpecialDinhTeaFactory` | `SpecialDinhTea` |
| `GrapefruitTeaFactory` | `GrapefruitTea` |
| `PremiumLotusTeaFactory` | `PremiumLotusTea` |

### 8. Concrete Product Classes: `PremiumMocCauTea`, `SpecialDinhTea`, `GrapefruitTea`, `PremiumLotusTea`
These concrete classes implement `getName()`, `getCategory()`, `getPrice()` abstract methods. The corresponding returned value of each method in those classes is described as below:

**Attention:** The price is before tax.

| Class | `getName()` | `getCategory()` | `getPrice()` |
| --- | --- | --- | --- |
| `PremiumMocCauTea` | `"Premium Moc Cau Tea"` | `TeaCategory.GREEN_TEA` | `450 000` |
| `SpecialDinhTea` | `"Special Dinh Tea"` | `TeaCategory.GREEN_TEA` | `1 300 000` |
| `GrapefruitTea` | `"Grapefruit Tea"` | `TeaCategory.SCENTED_TEA` | `1 000 000` |
| `PremiumLotusTea` | `"Premium Lotus Tea"` | `TeaCategory.SCENTED_TEA` | `2 000 000` |

---

## Tasks & Marking Criteria (Page 5/6)

### Tasks
1. **Class Implementation:**
   Implement the mentioned above classes following the OOP principles in Java code.
2. **Demonstration Program:**
   Write an `Application` class including the `main()` method which creates objects of the classes and demonstrates all functions.

### Marking Criteria
- **2. Implementation of the necessary classes (80 points)**
- **3. Demonstration Program (20 points):**
  - Correctly simulate the 4 creation for each `TeaFactory` object. (4 points)
  - Correctly simulate the 7 creation of `OrderedItem` objects for each `TeaFactory` object, the tea weight is your choice. (7 points)
    - 2 item of `SpecialDinhTeaFactory`
    - 2 item of `PremiumLotusTeaFactory`
    - 2 item of `GrapefruitTeaFactory`
    - 1 item of `PremiumMocCauTeaFactory`
  - Create `CartBuilder` object. (1 point)
  - Correctly simulate the adding of above `OrderedItem` object into `CartBuilder` object based on Builder Pattern flow. (7 points)
  - Create `Cart` object by invoking `CartBuilder.build()` method and correctly print all `orderedItem` objects. (1 points)

---

## Submission (Page 6/6)

**SUBMISSION:** Zip File with name: `<Student ID>_<Full name>`

This zip file contains:
1. `TeaCategory.java`
2. `Tax.java`
3. `Tea.java`
4. `OrderedItem.java`
5. `Cart.java`
6. `TeaFactory.java`
7. `SpecialDinhTea.java`
8. `SpecialDinhTeaFactory.java`
9. `GrapefruitTea.java`
10. `GrapefruitTeaFactory.java`
11. `PremiumLotusTea.java`
12. `PremiumLotusTeaFactory.java`
13. `PremiumMocCauTea.java`
14. `PremiumMocCauTeaFactory.java`
15. `Application.java`

------ End ------

**Lecturer's signature:** CAO KHẮC NGỌC LÂN
