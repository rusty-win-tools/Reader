using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly TextBox search = new() { PlaceholderText = "Search events and reports" };
    private readonly CheckBox savedOnly = new() { Content = "Saved only" };
    private readonly ListView events = new() { IsItemClickEnabled = true };
    private readonly TextBlock eventCount = Caption("Opening library…");
    private readonly TextBlock headline = Heading("Opening library…");
    private readonly TextBlock metadata = Caption("");
    private readonly TextBlock comparison = Caption("");
    private readonly ComboBox reports = new() { HorizontalAlignment = HorizontalAlignment.Stretch };
    private readonly ComboBox view = new() { MinWidth = 138 };
    private readonly StackPanel passages = new() { Spacing = 14, Padding = new Thickness(0, 0, 12, 10) };
    private readonly ScrollViewer articleView = new();
    private readonly TextBox publisher = new() { Header = "Publisher", MaxLength = 100, PlaceholderText = "Source name", Width = 190 };
    private readonly TextBox reportTitle = new() { Header = "Headline (optional)", MaxLength = 200 };
    private readonly TextBox published = new() { Header = "Date (optional)", PlaceholderText = "YYYY-MM-DD", MaxLength = 60, Width = 175 };
    private readonly TextBox paste = new()
    {
        Header = "Report text", AcceptsReturn = true, PlaceholderText = "Paste a report to compare it with earlier coverage…",
        TextWrapping = TextWrapping.Wrap, VerticalAlignment = VerticalAlignment.Stretch,
        VerticalContentAlignment = VerticalAlignment.Top, Padding = new Thickness(12), FontSize = 16
    };
    private readonly TextBox destinationFilter = new() { Header = "Find a destination", PlaceholderText = "Event name, number or latest source" };
    private readonly ComboBox destination = new() { HorizontalAlignment = HorizontalAlignment.Stretch };
    private readonly List<(ulong Id, string Description)> destinations = [];
    private readonly Button moveReport = new() { Content = "Move report" };
    private readonly Button mergeEvents = new() { Content = "Merge events" };
    private readonly Button separateReport = new() { Content = "Separate report" };
    private readonly TextBlock groupName = Heading("");
    private readonly TextBlock placement = Paragraph("");
    private readonly TextBlock provenance = Paragraph("");
    private readonly StackPanel manage = new() { Spacing = 12 };
    private readonly DispatcherTimer debounce = new() { Interval = TimeSpan.FromMilliseconds(280) };
    private readonly ProgressBar loading = new() { IsIndeterminate = true, Visibility = Visibility.Collapsed };
    private readonly Button favorite = new() { Content = "Save event", IsEnabled = false };
    private readonly TextBox feedAddress = new()
    {
        Header = "Public RSS or Atom address", PlaceholderText = "https://publisher.example/feed.xml", MaxLength = 2048
    };
    private readonly ListView feeds = new();
    private readonly TextBlock feedInfo = Caption("Choose Save address while reviewing a download.");
    private readonly ProgressBar downloading = new() { IsIndeterminate = true, Visibility = Visibility.Collapsed };
    private JsonElement selected;
    private bool busy, binding;
    private int pendingPage = -1;
    private bool HasReport => selected.ValueKind == JsonValueKind.Object;
    private ulong? EventId => HasReport ? selected.GetProperty("event").GetUInt64() : null;
    private ulong? ReportId => HasReport ? selected.GetProperty("id").GetUInt64() : null;
    private bool Draft => new[] { publisher, reportTitle, published, paste }.Any(box => box.Text.Length > 0);

    private static TextBlock Paragraph(string text) => new()
    {
        Text = text, FontSize = 16, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true, LineHeight = 24
    };

    private static Grid Layout(int fill, params FrameworkElement[] items)
    {
        var grid = new Grid { RowSpacing = 9 };
        for (int i = 0; i < items.Length; i++)
        {
            grid.RowDefinitions.Add(new RowDefinition { Height = i == fill ? new GridLength(1, GridUnitType.Star) : GridLength.Auto });
            Grid.SetRow(items[i], i);
            grid.Children.Add(items[i]);
        }
        return grid;
    }

    private static StackPanel Tools(params FrameworkElement[] controls)
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        foreach (var item in controls) row.Children.Add(item);
        return row;
    }

    private Button Command(string name, Func<Task> run, bool primary = false) => ActionButton(name, () => RunAsync(run), primary);

    private void BuildPages()
    {
        ReceivePathsAsync = ReviewFilesAsync;
        Root.AllowDrop = true;
        Root.DragOver += (_, e) =>
        {
            if (!e.DataView.Contains(StandardDataFormats.StorageItems)) return;
            e.Handled = true;
            e.AcceptedOperation = busy || hostDialog || hostCheckingClose ? DataPackageOperation.None : DataPackageOperation.Copy;
            e.DragUIOverride.Caption = "Review reports without subscribing";
        };
        Root.Drop += async (_, e) =>
        {
            if (!e.DataView.Contains(StandardDataFormats.StorageItems)) return;
            e.Handled = true;
            if (busy || hostDialog || hostCheckingClose) return;
            var deferral = e.GetDeferral();
            string[]? paths = null;
            try { await GuardAsync(async () => paths = (await e.DataView.GetStorageItemsAsync()).Select(f => f.Path).ToArray()); }
            finally { deferral.Complete(); }
            if (paths != null) await GuardAsync(() => ReviewFilesAsync(paths));
        };
        AutomationProperties.SetName(events, "Events, latest first");
        AutomationProperties.SetName(search, "Search reports, sources and headlines");
        AutomationProperties.SetName(reports, "Reports from oldest to newest");
        AutomationProperties.SetName(view, "Comparison filter");
        AutomationProperties.SetName(destination, "Choose a destination event");
        ScrollViewer.SetVerticalScrollBarVisibility(paste, ScrollBarVisibility.Auto);
        foreach (var option in new[] { "All passages", "New", "Repeated", "Changes", "Full report" }) view.Items.Add(option);
        view.SelectedIndex = 0;
        headline.TextWrapping = TextWrapping.Wrap;
        headline.MaxLines = 2;
        headline.TextTrimming = TextTrimming.CharacterEllipsis;
        comparison.TextWrapping = TextWrapping.Wrap;
        comparison.TextTrimming = TextTrimming.None;
        articleView.Content = passages;
        var columns = new Grid { ColumnSpacing = 12 };
        columns.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star), MinWidth = 230, MaxWidth = 320 });
        columns.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(2, GridUnitType.Star) });
        columns.Children.Add(Card(Layout(2, search, Row(savedOnly, eventCount, new TextBlock()), events)));
        var more = new MenuFlyout();
        void ReportAction(string label, Func<Task> action)
        {
            var item = new MenuFlyoutItem { Text = label };
            item.Click += async (_, _) => await GuardAsync(() => RunAsync(action));
            more.Items.Add(item);
        }
        ReportAction("Copy citation…", () => ShareAsync(false));
        ReportAction("Export report with citation…", () => ShareAsync(true));
        ReportAction("Undo or redo library change…", PreviousAsync);
        ReportAction("Library details and recovery…", LibraryAsync);
        olderReport.Click += async (_, _) => await GuardAsync(() => RunAsync(() => StepAsync(-1)));
        newerReport.Click += async (_, _) => await GuardAsync(() => RunAsync(() => StepAsync(1)));
        var timeline = Row(olderReport, reports, newerReport);
        var detail = Card(Layout(4, headline, Row(new TextBlock(), timeline, view), metadata, comparison, articleView,
            Row(favorite, new TextBlock(), Tools(new Button { Content = "More", Flyout = more },
                ActionButton("Organize", () => { GoTo(2); return Task.CompletedTask; })))));
        Grid.SetColumn(detail, 1);
        columns.Children.Add(detail);
        AddPage("Reading list", "\uE8F1", Layout(1, loading, columns),
            () => ShowPageAsync(() => RefreshAsync(EventId, ReportId)),
            Tools(ActionButton("Paste report", () => { GoTo(1); return Task.CompletedTask; }), Command("Import files", () => ReviewAsync(false), true)));
        AddPage("Add reports", "\uE8A5", Layout(3, Row(publisher, reportTitle, published),
            Caption("Use a date, a timestamp with a time zone or leave blank for import time. Text limit: 192 KiB."),
            Row(Heading("Paste a report"), new TextBlock(), Command("Clear draft", ClearDraftAsync)), paste,
            Caption("Files: RSS, Atom, XML, text, Markdown and saved HTML. Reader only imports local copies.")),
            commands: Tools(Command("Import files", () => ReviewAsync(false)), Command("Review pasted text", () => ReviewAsync(true), true)));

        groupName.TextWrapping = TextWrapping.Wrap;
        manage.Children.Add(groupName);
        manage.Children.Add(placement);
        manage.Children.Add(provenance);
        manage.Children.Add(Tools(Command("Rename event", () => LabelAsync(false)), Command("Edit source", () => LabelAsync(true))));
        manage.Children.Add(destinationFilter);
        manage.Children.Add(destination);
        manage.Children.Add(Tools(moveReport, mergeEvents));
        manage.Children.Add(Tools(separateReport, Command("Remove report", () => OrganizeAsync("remove"))));
        manage.Children.Add(Paragraph("Reader matches headline and opening words within seven days when both dates are known. New imports do not regroup existing reports."));
        destinationFilter.TextChanged += (_, _) => FilterDestinations();
        destination.SelectionChanged += (_, _) => moveReport.IsEnabled = mergeEvents.IsEnabled = destination.SelectedItem != null;
        moveReport.Click += async (_, _) => await GuardAsync(() => RunAsync(() => OrganizeAsync("move")));
        mergeEvents.Click += async (_, _) => await GuardAsync(() => RunAsync(() => OrganizeAsync("merge")));
        separateReport.Click += async (_, _) => await GuardAsync(() => RunAsync(() => OrganizeAsync("separate")));
        AddPage("Organize", "\uE8B7", new ScrollViewer { Content = Card(manage) }, () => ShowPageAsync(OrganizePageAsync),
            ActionButton("Back to reading", () => { GoTo(0); return Task.CompletedTask; }));
        AutomationProperties.SetName(feeds, "Saved feed addresses");
        var feedForm = Layout(-1, feedAddress, Paragraph("Offline by default. Use a final public HTTPS path without credentials, private tokens, query parameters or fragments. Each download needs your confirmation."),
            Command("Download once…", () => DownloadAsync(false), true), downloading);
        var saved = Layout(2, Heading("Saved addresses"), feedInfo, feeds,
            Tools(Command("Refresh…", () => DownloadAsync(true)), Command("Forget…", ForgetAsync)));
        AddPage("Public feeds", "\uE968", Layout(1, Card(feedForm), Card(saved)), () => ShowPageAsync(FeedsAsync),
            Command("Import local files", () => ReviewAsync(false)));

        events.ItemClick += async (_, e) =>
        {
            if (e.ClickedItem is ListViewItem { Tag: ulong id }) await GuardAsync(() => RunAsync(() => ReadAsync(id)));
        };
        reports.SelectionChanged += async (_, _) =>
        {
            if (!binding && EventId is ulong id && reports.SelectedItem is ComboBoxItem { Tag: ulong report })
                await GuardAsync(() => RunAsync(() => ReadAsync(id, report)));
        };
        view.SelectionChanged += (_, _) => { if (!binding) ShowPassages(); };
        favorite.Click += async (_, _) => await GuardAsync(() => RunAsync(ToggleSavedAsync));
        void Lookup()
        {
            if (binding) return;
            debounce.Stop();
            debounce.Start();
        }
        search.TextChanging += (_, _) => Lookup();
        savedOnly.Checked += (_, _) => Lookup();
        savedOnly.Unchecked += (_, _) => Lookup();
        debounce.Tick += async (_, _) =>
        {
            if (busy) return;
            debounce.Stop();
            if (hostIndex != 0) return;
            await GuardAsync(() => RunAsync(() => RefreshAsync(EventId, ReportId)));
        };
        void Shortcut(VirtualKey key, Func<Task> command, bool alt = false, bool reading = false)
        {
            var accelerator = new KeyboardAccelerator
            {
                Key = key, Modifiers = alt ? VirtualKeyModifiers.Menu : VirtualKeyModifiers.Control
            };
            accelerator.Invoked += async (_, e) =>
            {
                if (busy || hostDialog || hostCheckingClose || (reading && hostIndex is not (0 or 2))) return;
                e.Handled = true;
                await GuardAsync(command);
            };
            Root.KeyboardAccelerators.Add(accelerator);
        }
        Shortcut(VirtualKey.O, () => RunAsync(() => ReviewAsync(false)));
        Shortcut(VirtualKey.N, () => { GoTo(1); publisher.Focus(FocusState.Keyboard); return Task.CompletedTask; });
        Shortcut(VirtualKey.F, () => { GoTo(0); search.Focus(FocusState.Keyboard); search.SelectAll(); return Task.CompletedTask; });
        Shortcut(VirtualKey.D, () => RunAsync(ToggleSavedAsync), reading: true);
        Shortcut(VirtualKey.Left, () => RunAsync(() => StepAsync(-1)), alt: true, reading: true);
        Shortcut(VirtualKey.Right, () => RunAsync(() => StepAsync(1)), alt: true, reading: true);
        CanClosePreviewAsync = async () => !busy && (!Draft ||
            await ConfirmAsync("Discard this report?", "Your pasted report has not been added to the library.", "Discard"));
    }

    private async Task ToggleSavedAsync()
    {
        if (!HasReport) throw new InvalidOperationException("Choose an event in the reading list.");
        await CallAsync(new { op = "save", @event = EventId, saved = !selected.GetProperty("saved").GetBoolean() });
        await RefreshAsync(EventId, ReportId);
        if (hostIndex == 2) await OrganizePageAsync();
    }

    private async Task StepAsync(int delta)
    {
        int index = reports.SelectedIndex + delta;
        if (EventId is not ulong id || index < 0 || index >= reports.Items.Count) return;
        if (reports.Items[index] is ComboBoxItem { Tag: ulong report })
        {
            GoTo(0);
            pendingPage = -1;
            await ReadAsync(id, report);
        }
    }

    private Task ShowPageAsync(Func<Task> load)
    {
        if (!busy) return RunAsync(load);
        pendingPage = hostIndex;
        return Task.CompletedTask;
    }

    private async Task RunAsync(Func<Task> action)
    {
        if (busy || hostDialog) return;
        busy = true;
        loading.Visibility = Visibility.Visible;
        events.IsEnabled = reports.IsEnabled = favorite.IsEnabled = feeds.IsEnabled = view.IsEnabled = false;
        olderReport.IsEnabled = newerReport.IsEnabled = false;
        feedAddress.IsReadOnly = true;
        paste.IsReadOnly = publisher.IsReadOnly = reportTitle.IsReadOnly = published.IsReadOnly = true;
        try { await action(); }
        finally
        {
            favorite.IsEnabled = reports.IsEnabled = HasReport;
            olderReport.IsEnabled = reports.SelectedIndex > 0;
            newerReport.IsEnabled = reports.SelectedIndex >= 0 && reports.SelectedIndex + 1 < reports.Items.Count;
            events.IsEnabled = feeds.IsEnabled = view.IsEnabled = true;
            feedAddress.IsReadOnly = false;
            paste.IsReadOnly = publisher.IsReadOnly = reportTitle.IsReadOnly = published.IsReadOnly = false;
            loading.Visibility = Visibility.Collapsed;
            busy = false;
            int page = pendingPage;
            pendingPage = -1;
            if (page >= 0 && hostIndex == page)
                DispatcherQueue.TryEnqueue(() => { if (!hostClosing && hostIndex == page) GoTo(page); });
        }
    }

    private async Task RefreshAsync(ulong? preferred = null, ulong? report = null, bool reload = false)
    {
        JsonElement result;
        try { result = await CallAsync(new { op = "list", query = search.Text, saved = savedOnly.IsChecked == true, reload, confirmed = reload }); }
        catch (PreviewException) when (!HasReport)
        {
            eventCount.Text = "Unavailable";
            headline.Text = "Cannot open the library";
            metadata.Text = "Use More → Library details and recovery to try again.";
            throw;
        }
        if (reload) comparisonOrigin = null;
        events.Items.Clear();
        foreach (var e in result.GetProperty("events").EnumerateArray())
        {
            var name = Label((e.GetProperty("saved").GetBoolean() ? "★  " : "") + e.GetProperty("title"));
            name.TextWrapping = TextWrapping.Wrap;
            name.MaxLines = 3;
            var info = Caption($"{e.GetProperty("count")} reports  ·  {e.GetProperty("source")}");
            var item = new ListViewItem { Tag = e.GetProperty("id").GetUInt64(), Content = Layout(-1, name, info),
                Padding = new Thickness(8, 10, 8, 10), HorizontalContentAlignment = HorizontalAlignment.Stretch };
            events.Items.Add(item);
            if (Equals(item.Tag, preferred)) events.SelectedItem = item;
        }
        eventCount.Text = $"{events.Items.Count} / {result.GetProperty("total")}";
        if (events.SelectedIndex < 0 && events.Items.Count > 0) events.SelectedIndex = 0;
        if (events.SelectedItem is ListViewItem { Tag: ulong id })
        {
            await ReadAsync(id, preferred == id ? report : null);
            return;
        }
        selected = default;
        comparisonOrigin = null;
        reports.Items.Clear();
        favorite.Content = "Save event";
        headline.Text = "No events in this view";
        ToolTipService.SetToolTip(headline, null);
        metadata.Text = comparison.Text = "";
        passages.Children.Clear();
        passages.Children.Add(Paragraph("Import local reports or paste an article. Clear your search or Saved filter to see all events."));
    }

    private async Task ReadAsync(ulong id, ulong? report = null)
    {
        var result = await CallAsync(new { op = "report", @event = id, report });
        binding = true;
        try
        {
            if (EventId != id || (ReportId != result.GetProperty("id").GetUInt64() && view.SelectedIndex != 4))
                view.SelectedIndex = 0;
            selected = result;
            if (comparisonOrigin is { } origin && (origin.Event != EventId || origin.Earlier != ReportId))
                comparisonOrigin = null;
            reports.Items.Clear();
            foreach (var r in result.GetProperty("reports").EnumerateArray())
            {
                var item = new ComboBoxItem { Tag = r.GetProperty("id").GetUInt64(),
                    Content = $"#{r.GetProperty("id")}  ·  {r.GetProperty("source")}  ·  {r.GetProperty("when")}" };
                ToolTipService.SetToolTip(item, r.GetProperty("title").ToString());
                reports.Items.Add(item);
                if (Equals(item.Tag, ReportId)) reports.SelectedItem = item;
            }
            favorite.Content = selected.GetProperty("saved").GetBoolean() ? "Unsave event" : "Save event";
            headline.Text = selected.GetProperty("article").GetProperty("title").ToString();
            ToolTipService.SetToolTip(headline, headline.Text);
            metadata.Text = $"{selected.GetProperty("source")}  ·  {selected.GetProperty("when")}  ·  Report {reports.SelectedIndex + 1} of {reports.Items.Count}";
            ShowPassages();
        }
        finally { binding = false; }
    }

    private void ShowPassages()
    {
        if (!HasReport) return;
        articleView.ChangeView(null, 0, null, true);
        passages.Children.Clear();
        var article = selected.GetProperty("article");
        if (view.SelectedIndex == 4)
        {
            comparison.Text = $"Original source: {article.GetProperty("source")}";
            ShowFullReport(article);
            return;
        }
        int repeated = 0, changes = 0, index = 0;
        foreach (var detail in selected.GetProperty("passages").EnumerateArray())
        {
            int passage = index++;
            int repeats = detail.GetProperty("repeats").GetInt32();
            bool changed = detail.GetProperty("changed").GetBoolean();
            if (repeats > 0) repeated++;
            if (changed) changes++;
            if ((view.SelectedIndex == 1 && repeats > 0) || (view.SelectedIndex == 2 && repeats == 0) || (view.SelectedIndex == 3 && !changed)) continue;
            var block = new StackPanel { Spacing = 5 };
            string label = repeats == 0 ? "New" : $"Repeated in {repeats} earlier";
            if (selected.GetProperty("baseline").GetBoolean()) label = "Baseline";
            block.Children.Add(Label(label + (changed ? "  ·  Numbers or negation differ" : "")));
            block.Children.Add(Paragraph(detail.GetProperty("text").ToString()));
            int n = detail.GetProperty("matches").GetInt32();
            if (n > 0)
            {
                var earlier = detail.GetProperty("primary");
                ulong earlierId = earlier.GetProperty("report").GetUInt64();
                var actions = Tools(Command($"Read #{earlierId}", () => OpenEarlierAsync(earlierId)),
                    Command($"Compare all ({n})", () => EvidenceAsync(passage, detail.GetProperty("text").ToString())));
                block.Children.Add(Card(Layout(-1, Label(earlier.GetProperty("relation").ToString()),
                    Caption($"{earlier.GetProperty("source")}  ·  {earlier.GetProperty("when")}"),
                    Paragraph(earlier.GetProperty("excerpt").ToString()), actions)));
            }
            passages.Children.Add(block);
        }
        if (passages.Children.Count == 0) passages.Children.Add(Paragraph("No matching passages. Choose Full report for the complete text."));
        string counts = selected.GetProperty("baseline").GetBoolean() ? "First report · Baseline." :
            $"{index - repeated} new  ·  {repeated} repeated  ·  {changes} changes. Wording matches are not fact checks.";
        comparison.Text = (selected.GetProperty("partial").GetBoolean() ? "Partial comparison · See Full report for the rest. " : "") + counts;
    }

    private async Task EvidenceAsync(int passage, string text)
    {
        var history = new StackPanel { Spacing = 12 };
        history.Children.Add(Paragraph(text));
        ulong? read = null;
        var dialog = new ContentDialog { XamlRoot = Root.XamlRoot, RequestedTheme = Root.RequestedTheme, Title = "Earlier coverage", CloseButtonText = "Close",
            Content = new ScrollViewer { Content = history, MaxHeight = 420 } };
        int start = 0;
        var more = new Button { Content = "More matches" };
        more.Click += async (_, _) =>
        {
            more.IsEnabled = false;
            try { await GuardAsync(LoadAsync); }
            finally { more.IsEnabled = true; }
        };
        async Task LoadAsync()
        {
            var data = await CallAsync(new { op = "history", @event = EventId, report = ReportId, passage, start });
            if (start > 0) history.Children.Remove(more);
            foreach (var item in data.GetProperty("earlier").EnumerateArray())
            {
                ulong id = item.GetProperty("report").GetUInt64();
                var open = new Button { Content = $"Read report #{id}" };
                open.Click += (_, _) => { read = id; dialog.Hide(); };
                history.Children.Add(Card(Layout(-1, Label(item.GetProperty("relation").ToString()),
                    Caption($"{item.GetProperty("source")}  ·  {item.GetProperty("when")}"), Paragraph(item.GetProperty("text").ToString()), open)));
                start++;
            }
            if (start < data.GetProperty("total").GetInt32()) history.Children.Add(more);
        }
        await LoadAsync();
        await ShowReaderDialogAsync(dialog);
        if (read is ulong selectedReport) await OpenEarlierAsync(selectedReport);
    }

    private Task ReviewFilesAsync(string[] paths) => busy
        ? throw new InvalidOperationException("Finish reading or importing the current reports before trying another selection.")
        : RunAsync(() => ReviewAsync(false, paths));

    private async Task ReviewAsync(bool pasted, string[]? paths = null)
    {
        JsonElement result;
        if (pasted)
        {
            result = await CallAsync(new { op = "paste", source = publisher.Text, title = reportTitle.Text, date = published.Text, body = paste.Text });
        }
        else
        {
            if (paths == null)
            {
                var picker = new Microsoft.Windows.Storage.Pickers.FileOpenPicker(AppWindow.Id);
                foreach (var extension in new[] { ".rss", ".atom", ".xml", ".rdf", ".txt", ".md", ".html", ".htm" }) picker.FileTypeFilter.Add(extension);
                var files = await picker.PickMultipleFilesAsync();
                if (files == null || files.Count == 0) return;
                paths = files.Select(f => f.Path).ToArray();
            }
            if (!LocalInputPaths(paths))
                throw new InvalidOperationException("Select up to 64 files on local drives.");
            result = await CallAsync(new { op = "files", paths });
        }
        await ReviewBatchAsync(result, pasted);
    }

    private async Task ReviewBatchAsync(JsonElement result, bool pasted)
    {
        string? address = result.GetProperty("address").GetString();
        bool canRemember = address != null && !result.GetProperty("saved").GetBoolean();
        var remember = new CheckBox { Content = "Save address for manual refresh", Visibility = ShowIf(canRemember) };
        var reviews = new ListView { SelectionMode = ListViewSelectionMode.Multiple, MaxHeight = 280 };
        AutomationProperties.SetName(reviews, "Select reports to add");
        int duplicates = 0;
        foreach (var item in result.GetProperty("articles").EnumerateArray())
        {
            bool duplicate = item.GetProperty("duplicate").GetBoolean();
            if (duplicate) duplicates++;
            var entry = new ListViewItem
            {
                Tag = reviews.Items.Count, IsEnabled = !duplicate, HorizontalContentAlignment = HorizontalAlignment.Stretch,
                Content = Layout(-1, Label(item.GetProperty("title").ToString()), Caption(
                    (duplicate ? "Already imported  ·  " : "") + $"{item.GetProperty("source")}  ·  {item.GetProperty("when").GetString() ?? "Import time"}"),
                    Caption(item.GetProperty("origin").ToString()), Paragraph(item.GetProperty("excerpt").ToString()))
            };
            ToolTipService.SetToolTip(entry, item.GetProperty("origin").ToString());
            reviews.Items.Add(entry);
            if (!duplicate) reviews.SelectedItems.Add(entry);
        }
        var warnings = string.Join("\n", result.GetProperty("warnings").EnumerateArray().Select(w => w.ToString()));
        var addressLabel = Caption(address ?? "");
        addressLabel.Visibility = ShowIf(address != null);
        if (address != null) ToolTipService.SetToolTip(addressLabel, address);
        var all = new Button { Content = "Select new" };
        all.Click += (_, _) =>
        {
            reviews.SelectedItems.Clear();
            foreach (var row in reviews.Items.OfType<ListViewItem>().Where(i => i.IsEnabled)) reviews.SelectedItems.Add(row);
        };
        var none = new Button { Content = "Clear selection" };
        none.Click += (_, _) => reviews.SelectedItems.Clear();
        var prompt = new ContentDialog
        {
            XamlRoot = Root.XamlRoot, RequestedTheme = Root.RequestedTheme, Title = $"Review {reviews.Items.Count} reports",
            Content = Layout(-1, addressLabel, remember,
                new ScrollViewer { Content = Paragraph(warnings), MaxHeight = 90, Visibility = ShowIf(warnings.Length > 0) },
                Tools(all, none, Caption($"{duplicates} already added")), reviews),
            PrimaryButtonText = "Add selected", CloseButtonText = "Cancel", IsPrimaryButtonEnabled = reviews.SelectedItems.Count > 0
        };
        void Update()
        {
            int count = reviews.SelectedItems.Count;
            prompt.IsPrimaryButtonEnabled = count > 0 || remember.IsChecked == true;
            prompt.PrimaryButtonText = count > 0 ? $"Add {count} reports" : "Save address";
        }
        reviews.SelectionChanged += (_, _) => Update();
        remember.Click += (_, _) => Update();
        Update();
        var answer = await ShowReaderDialogAsync(prompt);
        if (answer != ContentDialogResult.Primary) { await CallAsync(new { op = "cancel" }); return; }
        var indices = reviews.SelectedItems.OfType<ListViewItem>().Select(item => (int)item.Tag).ToArray();
        var added = await CallAsync(new { op = "add", indices, confirmed = true, remember = remember.IsChecked == true });
        if (pasted) paste.Text = publisher.Text = reportTitle.Text = published.Text = "";
        if (indices.Length == 0)
        {
            await FeedsAsync();
            Notify("Saved the address for manual refresh.", InfoBarSeverity.Success);
            return;
        }
        await AfterChangeAsync(added);
    }

    private async Task FeedsAsync()
    {
        var result = await CallAsync(new { op = "feeds" });
        feeds.Items.Clear();
        foreach (var address in result.EnumerateArray())
            feeds.Items.Add(new ListViewItem { Tag = address.ToString(), Content = new TextBlock
                { Text = address.ToString(), TextWrapping = TextWrapping.Wrap }, HorizontalContentAlignment = HorizontalAlignment.Stretch });
        feedInfo.Text = feeds.Items.Count == 0 ? "Save an address while reviewing a download. Local imports never subscribe you." :
            "Select a feed to refresh it once or remove its shortcut. There is no background refresh.";
        if (feeds.Items.Count > 0) feeds.SelectedIndex = 0;
    }

    private string SelectedFeed() => feeds.SelectedItem is ListViewItem { Tag: string address }
        ? address : throw new InvalidOperationException("Select a saved address.");

    private async Task DownloadAsync(bool saved)
    {
        string input = saved ? SelectedFeed() : feedAddress.Text;
        var review = await CallAsync(new { op = "prepareFeed", address = input, saved });
        string address = review.GetProperty("address").ToString();
        var warning = Layout(-1, Paragraph("The publisher can see your IP address and this path. No library data is sent."),
            new ScrollViewer { MaxHeight = 170, Content = Paragraph(address) },
            Paragraph("Only confirm a public path with no private tokens. Redirects are not followed. Review entries before adding them."));
        var prompt = new ContentDialog
        {
            XamlRoot = Root.XamlRoot, RequestedTheme = Root.RequestedTheme, Title = "Contact this public feed?", Content = warning,
            PrimaryButtonText = "Download once", CloseButtonText = "Cancel", DefaultButton = ContentDialogButton.Close
        };
        var answer = await ShowReaderDialogAsync(prompt);
        if (answer != ContentDialogResult.Primary)
        {
            await CallAsync(new { op = "cancel" });
            return;
        }
        JsonElement batch;
        downloading.Visibility = Visibility.Visible;
        try { batch = await CallAsync(new { op = "download", address, confirmed = true }); }
        finally { downloading.Visibility = Visibility.Collapsed; }
        await ReviewBatchAsync(batch, false);
    }

    private async Task ForgetAsync()
    {
        string address = SelectedFeed();
        if (!await ConfirmAsync("Forget this feed?", $"{address}\nReports and their original source information will be kept.", "Forget")) return;
        await CallAsync(new { op = "forget", address, confirmed = true });
        await FeedsAsync();
    }

    private async Task PreviousAsync()
    {
        var result = await CallAsync(new { op = "previous" });
        if (!result.GetProperty("available").GetBoolean()) throw new InvalidOperationException("No library change in this session.");
        bool redo = result.GetProperty("redo").GetBoolean();
        string verb = redo ? "Redo" : "Undo";
        if (!await ConfirmAsync($"{verb} the last library change?", "Only Reader’s local library will change. Original files are unaffected.", verb)) return;
        await AfterChangeAsync(await CallAsync(new { op = redo ? "redo" : "undo", confirmed = true }));
    }

    private async Task ShareAsync(bool export)
    {
        if (!HasReport) throw new InvalidOperationException("Choose a report.");
        var response = await CallAsync(new { op = "citation", @event = EventId, report = ReportId });
        string citation = response.GetProperty("text").ToString();
        if (export)
        {
            var picker = new Microsoft.Windows.Storage.Pickers.FileSavePicker(AppWindow.Id)
            {
                SuggestedFileName = "Reader report", DefaultFileExtension = ".txt"
            };
            picker.FileTypeChoices.Add("Report and source information", new List<string> { ".txt" });
            if ((await picker.PickSaveFileAsync())?.Path is not string path) return;
            if (!LocalInputPaths([path])) throw new InvalidOperationException("Choose a local file.");
            await CallAsync(new { op = "export", @event = EventId, report = ReportId, path });
            Notify("Saved a new report with its citation.", InfoBarSeverity.Success);
        }
        else
        {
            if (!await ConfirmAsync("Copy citation including source details?", citation + "\nClipboard history may retain a copy.", "Copy")) return;
            var data = new DataPackage();
            data.SetText(citation);
            Clipboard.SetContent(data);
        }
    }

    private async Task OrganizePageAsync()
    {
        groupName.Text = HasReport ? selected.GetProperty("title").ToString() : "Choose an event in the reading list.";
        foreach (var item in manage.Children.Skip(1)) item.Visibility = ShowIf(HasReport);
        if (!HasReport) return;
        placement.Text = selected.GetProperty("reason").ToString();
        provenance.Text = $"Report #{ReportId}  ·  {selected.GetProperty("source")}  ·  {selected.GetProperty("article").GetProperty("title")}";
        separateReport.IsEnabled = reports.Items.Count > 1;
        destinations.Clear();
        destinationFilter.Text = "";
        FilterDestinations();
        var all = await CallAsync(new { op = "list" });
        foreach (var e in all.GetProperty("events").EnumerateArray())
        {
            ulong id = e.GetProperty("id").GetUInt64();
            if (id != EventId) destinations.Add((id, $"#{id}  ·  {e.GetProperty("title")}  ·  {e.GetProperty("count")} reports  ·  {e.GetProperty("source")}"));
        }
        FilterDestinations();
    }

    private void FilterDestinations()
    {
        destination.Items.Clear();
        moveReport.IsEnabled = mergeEvents.IsEnabled = false;
        string query = destinationFilter.Text.Trim();
        foreach (var (id, description) in destinations)
        {
            if (!description.Contains(query, StringComparison.OrdinalIgnoreCase)) continue;
            var item = new ComboBoxItem { Tag = id, Content = description };
            ToolTipService.SetToolTip(item, description);
            destination.Items.Add(item);
        }
        destinationFilter.IsEnabled = destinations.Count > 0;
        destination.IsEnabled = destination.Items.Count > 0;
        destination.PlaceholderText = destinations.Count == 0 ? "No other events yet" :
            destination.IsEnabled ? "Choose an event" : "No matching events";
    }

    private async Task LabelAsync(bool source)
    {
        var input = new TextBox { Header = source ? "Source label (clear for original)" : "Event name",
            MaxLength = source ? 100 : 200, Text = selected.GetProperty(source ? "source" : "title").ToString() };
        var dialog = new ContentDialog { XamlRoot = Root.XamlRoot, RequestedTheme = Root.RequestedTheme, Title = source ? "Edit source" : "Rename event",
            Content = input, PrimaryButtonText = "Save", CloseButtonText = "Cancel" };
        if (await ShowReaderDialogAsync(dialog) != ContentDialogResult.Primary) return;
        await CallAsync(new { op = source ? "relabel" : "rename", @event = EventId, report = ReportId, value = input.Text });
        if (EventId is ulong id) await ReadAsync(id, ReportId);
        await OrganizePageAsync();
    }

    private async Task OrganizeAsync(string op)
    {
        var target = destination.SelectedItem as ComboBoxItem;
        if ((op == "move" || op == "merge") && target == null) throw new InvalidOperationException("Choose the destination event.");
        string question = op switch
        {
            "move" => "Move this report to another event?",
            "merge" => $"Merge all {reports.Items.Count} reports into another event?",
            "separate" => "Start a separate event from this report?",
            _ => "Remove this report from Reader?"
        };
        string detail = op is "move" or "merge" ? $"Destination: {target?.Content}" : provenance.Text;
        if (!await ConfirmAsync(question, $"{detail}\n\nOnly the local library changes. Events with no reports are removed.", "Continue")) return;
        var result = await CallAsync(new { op, @event = EventId, report = ReportId, destination = target?.Tag, confirmed = true });
        await AfterChangeAsync(result, op == "remove" ? EventId : null);
    }

    private async Task AfterChangeAsync(JsonElement result, ulong? keepEvent = null)
    {
        if (keepEvent == null)
        {
            binding = true;
            search.Text = "";
            savedOnly.IsChecked = false;
            binding = false;
        }
        debounce.Stop();
        view.SelectedIndex = 0;
        ulong? Id(string name) => result.GetProperty(name).ValueKind == JsonValueKind.Number ? result.GetProperty(name).GetUInt64() : null;
        GoTo(0);
        pendingPage = -1;
        await RefreshAsync(Id("event") ?? keepEvent, Id("report"));
        Notify(result.GetProperty("message").ToString(), InfoBarSeverity.Success);
    }

    partial void OnPreviewClosed() => debounce.Stop();
}
