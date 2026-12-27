# Your first own TotK code

Now you put it together. Every example here is complete. Click **Put into my main.cpp** and the editor writes it into the right spot. Then press F5 and look at it in the game.

> tip: Nothing is saved until you press Ctrl+S or F5. If you don't like what the button did, Ctrl+Z takes it back.

{{do main | Open main.cpp of my mod}}

## 1. Text on the screen

> warn: Text needs a font that you have to add once. Do that first: {{link trouble}}, at the very bottom.

Drag the text around and change it. The code below it changes with you. If you like your version better than the one further down, use the button under it.

{{demo screen}}

The numbers mean: how far from the left, how far from the top, the size, the color, the text. The color is red, green, blue and how solid it is, each from 0 to 1.

```cpp draw
c.Text(500, 40, 1.2f, totk::Color4f{1, 1, 1, 1}, "Hello Hyrule!");
```

This goes into `OnDraw`, because that's where things are drawn. It has to be drawn again in every frame, that's why the line isn't in some "start" function.

## 2. Count the seconds

This one needs a variable, because it has to remember a number. It comes in three parts, and each part has its own place.

First make the box. It goes above `OnCalc`, so all functions can see it:

```cpp top
volatile int s_Seconds = 0;
```

Then count. `s_Frame` is already there and goes up by one every frame. `%` is what's left after dividing, so `s_Frame % 30 == 0` is true every 30th frame, once per second:

```cpp calc
if (s_Frame % 30 == 0) s_Seconds = s_Seconds + 1;
```

And show it. `%d` in the text is a gap where the number goes:

```cpp draw
c.Text(500, 80, 1.0f, totk::Color4f{1, 1, 0.5f, 1}, "%d seconds", s_Seconds);
```

> tip: `volatile` is needed for variables that one function writes and another one reads at the same time. Drawing and buttons run next to OnCalc, so use it for everything you share with them.

## 3. Do something when a button is pressed

The game tells you two things about the buttons, and the difference matters. **held** is everything that is down right now. **pressed** is only what went down in this very moment. Press ZL first, then Up, and go through the frames:

{{demo buttons}}

If you only asked for held, Link would jump again in every single frame. So we ask: is ZL held, and was Up just pressed?

Remember that Link should jump:

```cpp top
volatile bool s_Jump = false;
```

```cpp input
if ((held & input::ZL) && (pressed & input::Up)) {
    s_Jump = true;
    input::Swallow(input::Up);
}
```

`Swallow` hides the button from the game, otherwise it would react to it as well.

Then do it in `OnCalc`:

```cpp calc
if (s_Jump && s_Player != nullptr && !game::IsEventPlaying()) {
    totk::Vec3f pos = totk::ActorPos(s_Player);
    pos.y += 30;
    game::SetTransform(s_Player, pos, totk::ActorRot(s_Player));
}
s_Jump = false;
```

Every place in the world is three numbers. `y` is the height, `x` and `z` are the ground. Try it:

{{demo place}}

> warn: Always ask `s_Player != nullptr` before you do something with Link. On the title screen and while loading there is no Link, and the game crashes if you use him anyway.

## 4. Spawn something

Every 20 seconds a Cucco falls from the sky next to you.

```cpp calc
if (s_Player != nullptr && s_Frame % (20 * 30) == 0 && !game::IsEventPlaying()) {
    totk::Vec3f pos = totk::ActorPos(s_Player);
    pos.x += 2;
    pos.y += 5;
    game::RequestSpawn("Animal_Kokko_A", pos, totk::ActorRot(s_Player));
}
```

Change the name in quotation marks to spawn something else. The names are the same as in the Game files tab under `Pack/Actor`, without the `.pack.zs`. See {{link files}}.

## 5. Your own function

You need the same lines in two places? Give them a name instead of copying them:

```cpp top
void SpawnAboveLink(const char* name) {
    if (s_Player == nullptr) return;
    totk::Vec3f pos = totk::ActorPos(s_Player);
    pos.y += 10;
    game::RequestSpawn(name, pos, totk::ActorRot(s_Player));
}
```

`void` means it gives nothing back. `return` means stop here. Now one line is enough, for example with ZL and Down:

```cpp top
volatile bool s_Apple = false;
```

```cpp input
if ((held & input::ZL) && (pressed & input::Down)) s_Apple = true;
```

```cpp calc
if (s_Apple) SpawnAboveLink("Item_Fruit_A");
s_Apple = false;
```

## What next?

Change one thing at a time and test it. Add a function in Easy mode, click **Show the code** and read how it's done. Reading and changing code that works is the fastest way to learn.
