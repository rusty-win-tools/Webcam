using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.UI;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly List<Action<JsonElement>> bindings = [];
    private readonly StackPanel blurOptions = new(), fillColors = new() { Spacing = 8 }, masks = new() { Spacing = 10 };
    private readonly StackPanel oval = new() { Spacing = 8 }, key = new() { Spacing = 8 }, room = new() { Spacing = 8 };
    private readonly StackPanel lowerColor = new(), tolerance = new();
    private readonly ComboBoxItem photoItem = new() { Content = "Photo", IsEnabled = false };
    private readonly Image photoPreview = new() { Stretch = Stretch.Uniform, MaxHeight = 154 };
    private readonly Button choosePhoto = new() { Content = "Choose photo…" };
    private readonly TextBlock photoName = Wrap(""), roomState = Wrap("");
    private readonly Button sample = new(), cancelSample = new() { Content = "Cancel sample" }, forget = new() { Content = "Forget room" };
    private JsonElement natural, committed;
    private JsonObject draft = new();
    private Task? writing;
    private bool filling, pending, sceneDirty, previousDirty, haveRoom, sampling;

    private void FillControls(JsonElement source)
    {
        committed = source;
        draft = source.Deserialize<JsonObject>() ?? throw new JsonException("Invalid camera settings.");
        RenderSettings(source);
    }

    private void RenderSettings(JsonElement source)
    {
        filling = true;
        try
        {
            foreach (var update in bindings) update(source);
            ShowBackgroundOptions();
        }
        finally { filling = false; }
    }

    private void Change<T>(string section, string field, T value)
    {
        if (filling || !CanEdit || draft[section] is not JsonObject group) return;
        group[field] = JsonSerializer.SerializeToNode(value);
        if (section == "background" && field is "fill" or "mask") ShowBackgroundOptions();
        QueueSettings();
    }

    private Task ResetSectionAsync(string section)
    {
        if (CanEdit)
        {
            draft[section] = natural.GetProperty(section).Deserialize<JsonObject>();
            RenderSettings(JsonSerializer.SerializeToElement(draft));
            QueueSettings();
        }
        return Task.CompletedTask;
    }

    private void QueueSettings()
    {
        sceneDirty = pending = true;
        if (writing == null || writing.IsCompleted) writing = GuardAsync(WriteSettingsAsync);
    }

    private async Task WriteSettingsAsync()
    {
        // One outstanding render plan; slider movements replace the next one.
        while (pending)
        {
            await Task.Delay(30);
            pending = false;
            var look = JsonSerializer.SerializeToElement(draft);
            try
            {
                await CommandAsync(new { op = "configure", look });
                committed = look;
            }
            catch (PreviewException)
            {
                pending = false;
                FillControls(committed);
                throw;
            }
        }
    }

    private ComboBox Choice<T>(string section, string field, string header, params (T Value, string Name)[] options)
    {
        var list = new ComboBox { Header = header, HorizontalAlignment = HorizontalAlignment.Stretch };
        foreach (var (_, name) in options)
            list.Items.Add(name == "Photo" ? photoItem : new ComboBoxItem { Content = name });
        list.SelectionChanged += (_, _) =>
        {
            if (list.SelectedIndex >= 0) Change(section, field, options[list.SelectedIndex].Value);
        };
        bindings.Add(look =>
        {
            var item = look.GetProperty(section).GetProperty(field).Deserialize<T>();
            list.SelectedIndex = Array.FindIndex(options, option => EqualityComparer<T>.Default.Equals(option.Value, item));
        });
        return list;
    }

    private CheckBox Check(string section, string field, string title)
    {
        var check = new CheckBox { Content = Wrap(title), HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Stretch };
        AutomationProperties.SetName(check, title);
        check.Click += (_, _) => Change(section, field, check.IsChecked == true);
        bindings.Add(look => check.IsChecked = look.GetProperty(section).GetProperty(field).GetBoolean());
        return check;
    }

    private FrameworkElement Level(string section, string field, string title, int min, int max, string unit = "")
    {
        var slider = new Slider { Minimum = min, Maximum = max, StepFrequency = 1, SmallChange = 1 };
        var value = RustyUi.Cell("", true);
        AutomationProperties.SetName(slider, title);
        void ShowValue() => value.Text = $"{slider.Value:0}{unit}";
        slider.ValueChanged += (_, _) =>
        {
            ShowValue();
            Change(section, field, (int)Math.Round(slider.Value));
        };
        bindings.Add(look =>
        {
            slider.Value = look.GetProperty(section).GetProperty(field).GetDouble();
            ShowValue();
        });
        return new StackPanel { Children = { RustyUi.Cells((Hint(title), 1.8), (value, 1)), slider } };
    }

    private static Grid Adjustments(params FrameworkElement[] items) => RustyUi.Tiles(items, 134, 2);

    private FrameworkElement Framing()
    {
        var edges = Adjustments(
            Level("framing", "left", "Left", 0, 45, "%"),
            Level("framing", "right", "Right", 0, 45, "%"),
            Level("framing", "top", "Top", 0, 45, "%"),
            Level("framing", "bottom", "Bottom", 0, 45, "%"));
        var canvas = Card(Column(Heading("Canvas"),
            Adjustments(Choice("canvas", "aspect", "Aspect ratio", ("Wide", "16:9   Wide"), ("Classic", "4:3   Classic"),
                ("Square", "1:1   Square"), ("Tall", "9:16   Vertical")),
                Choice("canvas", "resolution", "Short edge", ("Small", "360 px"), ("Hd", "720 px"), ("Full", "1080 px"))),
            Choice("framing", "quarter_turns", "Rotate clockwise", (0, "0°"), (1, "90°"), (2, "180°"), (3, "270°")),
            Check("framing", "mirror", "Mirror preview, output and PNG"), guides));
        var crop = new Expander { Header = "Crop edges", Content = Column(Hint("Remove a percentage before zooming."), edges),
            HorizontalAlignment = HorizontalAlignment.Stretch, HorizontalContentAlignment = HorizontalAlignment.Stretch };
        var position = Card(Column(Heading("Position and crop"), Level("framing", "zoom", "Zoom", 100, 400, "%"),
            Adjustments(Level("framing", "pan_x", "Across", 0, 100, "%"), Level("framing", "pan_y", "Down", 0, 100, "%")),
            Hint("Drag the preview to pan when the aspect ratio or zoom leaves room."), crop,
            ActionButton("Reset framing", () => ResetSectionAsync("framing"))));
        return Column(canvas, position);
    }

    private FrameworkElement Grading() => Card(Column(Heading("Color and light"),
        Choice("color", "filter", "Filter", ("Natural", "Natural"), ("Warm", "Warm"), ("Cool", "Cool"),
            ("Vivid", "Vivid"), ("Mono", "Monochrome"), ("Film", "Film")),
        RustyUi.Tiles(new[] { Level("color", "light", "Light", -60, 60),
            Level("color", "contrast", "Contrast", 40, 180, "%"),
            Level("color", "saturation", "Saturation", 0, 200, "%"),
            Level("color", "warmth", "Warmth", -50, 50) }, 184, 2),
        Hint("Adjustments affect the camera, not a replacement background. Color keying uses the original colors."),
        ActionButton("Reset color", () => ResetSectionAsync("color"))));

    private Button Swatch(string field, string title)
    {
        var chip = new Border { Width = 26, Height = 24, CornerRadius = new(5) };
        var code = RustyUi.Cell("", true);
        var label = Wrap(title);
        label.VerticalAlignment = VerticalAlignment.Center;
        var button = new Button { Content = Row(chip, label, code), HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Stretch };
        Color selected = default;
        void Paint(Color color)
        {
            selected = color;
            chip.Background = new SolidColorBrush(color);
            code.Text = $"#{color.R:X2}{color.G:X2}{color.B:X2}";
            AutomationProperties.SetName(button, $"{title} {code.Text}");
        }
        var picker = new ColorPicker { IsAlphaEnabled = false };
        var flyout = new Flyout();
        var done = new Button { Content = "Use color", Style = StyleFor("AccentButtonStyle") };
        done.Click += (_, _) =>
        {
            flyout.Hide();
            if (!CanEdit) return;
            var c = picker.Color;
            Paint(c);
            Change("background", field, new int[] { c.R, c.G, c.B });
            if (field == "key" && Math.Max(c.R, Math.Max(c.G, c.B)) - Math.Min(c.R, Math.Min(c.G, c.B)) < 20)
                Notify("Choose a more saturated key color for clearer separation.", InfoBarSeverity.Warning);
        };
        var actions = RustyUi.Toolbar();
        if (field == "key")
        {
            var green = new Button { Content = "Green" };
            var blue = new Button { Content = "Blue" };
            green.Click += (_, _) => picker.Color = Color.FromArgb(255, 0, 255, 0);
            blue.Click += (_, _) => picker.Color = Color.FromArgb(255, 0, 0, 255);
            actions.Children.Add(green);
            actions.Children.Add(blue);
        }
        actions.Children.Add(done);
        flyout.Content = new ScrollViewer { Content = Column(picker, actions), MaxHeight = 420 };
        flyout.Opening += (_, _) => picker.Color = selected;
        button.Flyout = flyout;
        bindings.Add(look =>
        {
            var rgb = look.GetProperty("background").GetProperty(field);
            Paint(Color.FromArgb(255, rgb[0].GetByte(), rgb[1].GetByte(), rgb[2].GetByte()));
        });
        return button;
    }

    private FrameworkElement Background()
    {
        AutomationProperties.SetName(photoPreview, "Selected background image");
        photoName.IsTextSelectionEnabled = true;
        ToolTipService.SetToolTip(choosePhoto, "Choose a local PNG or JPEG (Ctrl+O)");
        choosePhoto.Click += async (_, _) => await GuardAsync(ChoosePhotoAsync);
        var source = Choice("background", "fill", "Fill", ("Original", "Original"), ("Blur", "Blur"),
            ("Solid", "Solid"), ("Gradient", "Gradient"), ("Photo", "Photo"));
        blurOptions.Children.Add(Level("background", "blur", "Blur", 1, 14));
        fillColors.Children.Add(Swatch("top", "Top / base"));
        lowerColor.Children.Add(Swatch("bottom", "Bottom"));
        fillColors.Children.Add(lowerColor);
        oval.Children.Add(Hint("Keep a fixed oval sharp. The oval does not track a person."));
        oval.Children.Add(Adjustments(Level("background", "radius_x", "Width", 8, 90, "%"),
            Level("background", "radius_y", "Height", 8, 90, "%"),
            Level("background", "center_x", "Center across", 0, 100, "%"),
            Level("background", "center_y", "Center down", 0, 100, "%")));
        key.Children.Add(Swatch("key", "Remove"));
        key.Children.Add(Check("background", "despill", "Reduce edge spill"));
        key.Children.Add(Hint("Raise tolerance until an evenly lit backdrop disappears."));
        sample.Click += async (_, _) => await GuardAsync(() => RunAsync(async () =>
        {
            if (await ConfirmAsync("Sample the empty room?",
                "Step out of frame for three seconds. The reference stays in memory until you forget it or stop the camera. Clean output will go black.",
                "Start countdown")) await CommandAsync(new { op = "sample", confirmed = true });
        }));
        async void ClearRoom(object sender, RoutedEventArgs e) =>
            await GuardAsync(() => RunAsync(() => CommandAsync(new { op = "clear_room" })));
        forget.Click += ClearRoom;
        cancelSample.Click += ClearRoom;
        room.Children.Add(RustyUi.Inset(roomState));
        room.Children.Add(RustyUi.Toolbar(sample, cancelSample));
        room.Children.Add(Hint("Keep the camera still. Resample if the position or lighting changes."));
        tolerance.Children.Add(Level("background", "tolerance", "Tolerance", 1, 150));
        var mask = Choice("background", "mask", "Foreground", ("Oval", "Oval"),
            ("Chroma", "Color key"), ("Room", "Room"));
        masks.Children.Add(Card(Column(mask, oval, key, room, tolerance,
            Level("background", "softness", "Softness", 1, 75))));
        choosePhoto.VerticalAlignment = VerticalAlignment.Bottom;
        var fill = Card(Column(RustyUi.Pair(source, choosePhoto, 294, 1.1), photoPreview, photoName,
            Hint("Choose or drop one local JPEG or PNG, up to 48 MiB, 24 MP and 8192 pixels per side."),
            blurOptions, fillColors, forget,
            Wrap("Effects are not privacy masks. Check the result before sharing.")));
        return Column(fill, masks);
    }

    private async Task ChoosePhotoAsync()
    {
        if (!CanEdit) return;
        if (await OpenFileAsync(".jpg", ".jpeg", ".png") is { } path)
            await ImportBackgroundAsync([path]);
    }

    private Task ImportBackgroundAsync(string[] paths) => ImportBackgroundAsync(paths, null);

    private async Task ImportBackgroundAsync(string[] paths, Scene? relink)
    {
        await EnsureReadyAsync();
        if (!CanEdit) throw new InvalidOperationException("Finish the current operation and resume the preview before changing the background.");
        if (paths.Length != 1 || !Path.IsPathFullyQualified(paths[0]) || paths[0].Length < 3 ||
            !char.IsAsciiLetter(paths[0][0]) || paths[0][1] != ':' || paths[0][2] != '\\' ||
            new DriveInfo(paths[0][..3]).DriveType == DriveType.Network)
            throw new ArgumentException("Choose one local JPEG or PNG background at a time.");
        await RunAsync(async () =>
        {
            if ((sceneDirty || previousDirty || sending) && !await ConfirmAsync("Change the background?",
                "The current look will be available with Swap. This replaces the previous comparison and blanks clean output. Save any changes you want to keep first.", "Change background")) return;
            await CommandAsync(new { op = relink == null ? "photo" : "relink", paths, name = relink?.Name, expected = relink?.Look });
            previousDirty = sceneDirty;
            sceneDirty = true;
            GoTo(1);
            Notify(relink == null ? "Background loaded locally. This does not start the camera or share video." :
                $"Replacement previewed. Choose Update on “{relink.Name}” in Scenes to keep this path.", InfoBarSeverity.Success);
        });
    }

    private void ShowBackgroundOptions()
    {
        if (draft["background"] is not JsonObject b) return;
        string? fill = b["fill"]?.ToString(), mask = b["mask"]?.ToString(), file = b["file"]?.ToString();
        photoItem.IsEnabled = !string.IsNullOrEmpty(file);
        choosePhoto.Content = photoItem.IsEnabled ? "Change photo…" : "Choose photo…";
        photoName.Text = Path.GetFileName(file) ?? "";
        photoPreview.Visibility = photoName.Visibility = ShowIf(fill == "Photo");
        ToolTipService.SetToolTip(photoName, file);
        blurOptions.Visibility = ShowIf(fill == "Blur");
        fillColors.Visibility = ShowIf(fill is "Solid" or "Gradient" or "Photo");
        lowerColor.Visibility = ShowIf(fill == "Gradient");
        masks.Visibility = ShowIf(fill != "Original");
        oval.Visibility = ShowIf(mask == "Oval");
        key.Visibility = ShowIf(mask == "Chroma");
        room.Visibility = ShowIf(mask == "Room");
        tolerance.Visibility = ShowIf(mask != "Oval");
    }

    private void UpdateRoom(JsonElement state)
    {
        haveRoom = state.GetProperty("has_room").GetBoolean();
        var countdown = state.GetProperty("sampling");
        sampling = countdown.ValueKind == JsonValueKind.Number;
        sample.Content = haveRoom ? "Resample room  ·  3 s" : "Sample empty room  ·  3 s";
        sample.IsEnabled = mode == "Live";
        sample.Visibility = ShowIf(!sampling);
        cancelSample.Visibility = ShowIf(sampling);
        forget.Visibility = ShowIf(haveRoom && !sampling);
        roomState.Text = sampling ? $"Leave the frame  ·  {countdown.GetDouble():0.0} s"
            : haveRoom ? "Room reference ready" : Active ? "Sample the room to finish this look." : "Start the camera to sample a room.";
    }
}
