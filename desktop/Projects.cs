using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Effects;
using J=System.Collections.Generic.Dictionary<string,object>;

namespace GptApi {
public class ProjectSource {
    public string Project,Root,Bookmark;
    public string Name(){return Path.GetFileName(Root.TrimEnd('\\'));}
}
partial class Shell : Window {
    Border projectOverlay;
    List<ProjectSource> ProjectSources(string name){
        return (history.Sources??new List<ProjectSource>()).Where(s=>s!=null&&s.Project==name&&
            !string.IsNullOrEmpty(s.Root)&&!string.IsNullOrEmpty(s.Bookmark)).ToList();
    }
    string ProjectProblem(string name,string original){
        if(frozen)return "本机历史暂时无法写入。";
        if(name==""||name.Length>90||name.Any(char.IsControl))return "请输入 1 至 90 个字符的项目名称。";
        if(history.Projects.Any(p=>p!=original&&String.Equals(name,p,StringComparison.OrdinalIgnoreCase)))return "已有同名项目，请换个名称。";
        return "";
    }
    // Project names, chat membership and local folder references change in one DPAPI write.
    void StoreProject(string original,string name,List<ProjectSource> folders){
        if(frozen)throw new InvalidOperationException("本机历史暂时无法写入。");
        bool create=original==null,remove=name==null;
        if(!create&&!history.Projects.Contains(original))throw new InvalidOperationException("项目已变更，请重新打开。");
        if(!remove){
            var issue=ProjectProblem(name,original);
            if(issue!="")throw new InvalidOperationException(issue);
        }
        var names=history.Projects;
        var sources=history.Sources;
        var previous=history.Active;
        var chats=create?new Chat[0]:history.Chats.Where(c=>c.Project==original).ToArray();
        try{
            history.Projects=new List<string>(names);
            if(create)history.Projects.Add(name);
            else if(remove)history.Projects.Remove(original);
            else history.Projects[names.IndexOf(original)]=name;
            history.Sources=(sources??new List<ProjectSource>()).Where(s=>s!=null&&s.Project!=original).ToList();
            if(!remove)foreach(var f in folders)
                history.Sources.Add(new ProjectSource{Project=name,Root=f.Root,Bookmark=f.Bookmark});
            foreach(var c in chats)c.Project=name??"";
            history.Active=create||activeChat==null?null:activeChat.Id;
            SavePrivate("chats",history);
        }catch{
            history.Active=previous;history.Sources=sources;history.Projects=names;
            foreach(var c in chats)c.Project=original;
            throw new IOException("保存失败，请检查本机存储空间。");
        }
    }
    void RemoveProject(string name){
        if(!Confirm("移除项目「"+name+"」？对话将保留在最近列表，本机文件不会删除。"))return;
        StoreProject(name,null,null);
        if(project==name){project="";mode="ask";ResetWorkspace();}
        BuildWorkspace();
    }
    void ProjectOptions(Button anchor,string name){
        var menu=MenuStack(190);
        MenuAction(menu,"new","编辑项目",()=>ProjectEditor(name));
        MenuAction(menu,"close","移除项目",()=>RemoveProject(name));
        Flyout(anchor,menu);
    }
    void ProjectMenu(Button anchor){
        if(working!=null||selectingWorkspace)return;
        var menu=MenuStack(266);
        MenuAction(menu,"folder-add","创建项目",Projects);
        if(HasRight("files")){
            var linked=ProjectSources(project);
            if(linked.Count>0){
                Divider(menu);
                var label=Caption("源文件夹",12,muted);label.Margin=new Thickness(9,4,4,3);menu.Children.Add(label);
                var items=MenuStack(242);
                foreach(var f in linked){
                    var b=ItemButton("folder",f.Name(),()=>{CloseMenu();ConnectSource(f);},
                        String.Equals(f.Root,workspaceRoot,StringComparison.OrdinalIgnoreCase));
                    b.ToolTip=f.Root;items.Children.Add(b);
                }
                menu.Children.Add(new ScrollViewer{Content=items,MaxHeight=128,VerticalScrollBarVisibility=ScrollBarVisibility.Auto});
            }
            MenuAction(menu,"laptop",workspaceRoot!=""?"更换本机文件夹":linked.Count>0?"选择其他本机文件夹":"选择本机文件夹",ChooseWorkspace);
            if(workspaceRoot!="")MenuAction(menu,"close","断开当前文件夹",()=>{ResetWorkspace();BuildWorkspace();});
        }
        if(history.Projects.Count>0){
            Divider(menu);
            var list=MenuStack(242);
            MenuAction(list,"","全部对话",()=>JumpProject(""),project=="");
            foreach(string name in history.Projects)
                MenuAction(list,"folder",name,()=>JumpProject(name),project==name);
            menu.Children.Add(new ScrollViewer{Content=list,MaxHeight=164,VerticalScrollBarVisibility=ScrollBarVisibility.Auto});
        }
        Flyout(anchor,menu);
    }
#if TEST_UI
    Func<string,object,Task<J>> mockSource;
#endif
    Task<J> ProjectCall(string task,object step,CancellationToken token=default(CancellationToken)){
        CheckLocal("choose");
#if TEST_UI
        if(mockSource!=null)return mockSource(task,step);
#endif
        return Act(task,step,"ask",token);
    }
    // Bind a fresh scope only to the folder returned by Rust. Paths from history are labels.
    async Task UseSource(ProjectSource source,CancellationToken token=default(CancellationToken)){
        if(selectingWorkspace)throw new InvalidOperationException("请先完成文件夹选择。");
        var old=workspaceTask;var task=GuidText();int epoch=generation;
        selectingWorkspace=true;
        try{
            var result=await ProjectCall(task,new{kind="use_source",bookmark=source.Bookmark},token);
            if(epoch!=generation||old!=workspaceTask)throw new OperationCanceledException();
            string root=S(result,"root");
            if(root==""||!String.Equals(root,source.Root,StringComparison.OrdinalIgnoreCase))
                throw new InvalidOperationException("源文件夹已变化，请重新添加。");
            CheckLocal("choose");
            workspaceTask=task;workspaceRoot=root;WorkspaceGit=GitMarker(root);mode="ask";
        }catch{
            if(epoch==generation&&old==workspaceTask)ResetWorkspace();
            throw;
        }finally{selectingWorkspace=false;}
    }
    async void ConnectSource(ProjectSource source){
        if(working!=null||selectingWorkspace||source.Project!=project)return;
        var page=Content as UIElement;
        page.IsEnabled=false;
        try{await UseSource(source);}
        catch(Exception e){if(UserData!=null)Warn(e.Message);}
        finally{page.IsEnabled=true;if(UserData!=null&&working==null)BuildWorkspace();}
    }
    // Restoring history grants no access. Prompt only when a local request needs a directory.
    async Task ResolveProjectFolder(CancellationToken token){
        var linked=ProjectSources(project);
        if(linked.Count==0){await PickRoot(token);return;}
        var win=PanelWindow("选择源文件夹",474,Math.Min(480,164+linked.Count*65));
        var content=new DockPanel{Margin=new Thickness(18)};
        DockIt(content,Txt("本次聊天使用哪个文件夹？",16,true),Dock.Top);
        ProjectSource selected=null;
        var cancel=Btn("取消",win.Close);cancel.IsCancel=true;
        var footer=Row(Btn("选择其他文件夹",()=>win.DialogResult=true),cancel);
        footer.HorizontalAlignment=HorizontalAlignment.Right;DockIt(content,footer,Dock.Bottom);
        var rows=new StackPanel{Margin=new Thickness(0,8,0,6)};
        foreach(var f in linked){
            var caption=new StackPanel();
            caption.Children.Add(Caption(f.Name(),13.5,ink,true));caption.Children.Add(Caption(f.Root,12,muted));
            var row=Quiet(f.Name(),()=>{selected=f;win.DialogResult=true;},caption);
            row.HorizontalContentAlignment=HorizontalAlignment.Stretch;row.ToolTip=f.Root;rows.Children.Add(row);
        }
        content.Children.Add(new ScrollViewer{Content=rows,VerticalScrollBarVisibility=ScrollBarVisibility.Auto});
        win.Content=content;
        if(win.ShowDialog()!=true)throw new OperationCanceledException("已取消选择文件夹。");
        token.ThrowIfCancellationRequested();
        if(selected==null)await PickRoot(token);else await UseSource(selected,token);
    }
    void Projects(){ProjectEditor(null);}
    void ProjectEditor(string original){
        if(working!=null||selectingWorkspace||projectOverlay!=null||history==null)return;
        CloseMenu();
        var active=(Grid)Content;
        var panels=active.Children.OfType<UIElement>().Where(el=>el.IsEnabled).ToArray();
        Border overlay=null;
        Action<bool> close=changed=>{
            if(projectOverlay!=overlay)return;
            CloseMenu();projectOverlay=null;
            active.Children.Remove(overlay);
            foreach(var panel in panels)panel.IsEnabled=true;
            if(changed)BuildWorkspace();
            composer.Focus();
        };
        overlay=ProjectForm(original,close);
        projectOverlay=overlay;
        foreach(var panel in panels)panel.IsEnabled=false;
        Grid.SetColumnSpan(overlay,2);
        active.Children.Add(overlay);
    }
    Button ProjectPill(string title,Action click,bool primary){
        var b=Btn(title,click);
        b.Margin=new Thickness(0);b.Padding=new Thickness(0);b.BorderThickness=new Thickness(0);
        b.Template=projectPill;
        b.Background=primary?(theme==2?Brushes.White:accent):(theme==2?Hex("#3A3A3A"):soft);
        b.Foreground=primary?(theme==2?Hex("#242424"):Brushes.White):ink;
        b.Width=primary?78:65;b.Height=primary?36:25;b.FontSize=primary?13:12;
        b.HorizontalContentAlignment=HorizontalAlignment.Center;
        AutomationProperties.SetName(b,title);
        if(!primary)b.Content=Row(Symbol("folder-add",15),Caption(" 添加",12,ink,true));
        return b;
    }
    static readonly ControlTemplate projectPill=(ControlTemplate)System.Windows.Markup.XamlReader.Parse(@"
        <ControlTemplate xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml' TargetType='Button'>
          <Border Background='{TemplateBinding Background}' CornerRadius='24'>
            <ContentPresenter VerticalAlignment='Center' HorizontalAlignment='Center'/>
          </Border>
          <ControlTemplate.Triggers>
            <Trigger Property='IsMouseOver' Value='True'><Setter Property='Opacity' Value='.84'/></Trigger>
            <Trigger Property='IsPressed' Value='True'><Setter Property='Opacity' Value='.62'/></Trigger>
            <Trigger Property='IsEnabled' Value='False'><Setter Property='Opacity' Value='.48'/></Trigger>
          </ControlTemplate.Triggers>
        </ControlTemplate>");
    Border ProjectForm(string original,Action<bool> close){
        var folders=ProjectSources(original);
        bool edit=original!=null,canPick=HasRight("files"),busy=false,rebuild=false;
        bool wasLinked=folders.Any(f=>String.Equals(f.Root,workspaceRoot,StringComparison.OrdinalIgnoreCase));
        int epoch=generation;
        var body=new StackPanel();
        var dark=theme==2;
        var surface=dark?Hex("#2B2B2B"):paper;
        var line=dark?Hex("#414141"):edge;
        var focus=dark?Hex("#269CF7"):accent;
        var head=new DockPanel{Height=28,Margin=new Thickness(0,0,0,18)};
        Action cancel=()=>{if(!busy)close(rebuild);};
        var x=Tiny("close","关闭",cancel,16);x.Width=x.Height=x.MinHeight=24;
        DockIt(head,x,Dock.Right);
        head.Children.Add(Caption(edit?"编辑项目":"创建项目",18,ink,true));body.Children.Add(head);
        var label=Caption("项目名称",12.5,ink,true);label.Margin=new Thickness(0,0,0,8);body.Children.Add(label);
        var input=Box(original??"");input.Background=Brushes.Transparent;input.BorderThickness=new Thickness(0);
        input.FontSize=13;input.Margin=new Thickness(0);input.Padding=new Thickness(6,0,10,0);
        input.MaxLength=90;input.Name="ProjectName";input.AllowDrop=false;
        AutomationProperties.SetName(input,"项目名称");
        var inputRow=new DockPanel();
        var mark=new Border{Width=40,BorderBrush=line,BorderThickness=new Thickness(0,0,1,0),Child=Symbol("folder",16)};
        DockIt(inputRow,mark,Dock.Left);
        var placeholder=Caption("哥本哈根之旅",13,muted);placeholder.Opacity=.82;
        placeholder.IsHitTestVisible=false;placeholder.Margin=new Thickness(9,0,6,0);
        var box=new Grid();box.Children.Add(placeholder);box.Children.Add(input);inputRow.Children.Add(box);
        var frame=Card(inputRow,surface,0,12);frame.BorderBrush=focus;frame.Height=40;body.Children.Add(frame);
        frame.MouseLeftButtonDown+=(s,e)=>{if(!input.IsKeyboardFocusWithin)input.Focus();};
        input.GotKeyboardFocus+=(s,e)=>frame.BorderBrush=focus;
        input.LostKeyboardFocus+=(s,e)=>frame.BorderBrush=line;
        var srcLabel=Caption("源文件夹",12.5,ink,true);srcLabel.Margin=new Thickness(0,12,0,8);
        body.Children.Add(srcLabel);
        var picker=new StackPanel{VerticalAlignment=VerticalAlignment.Center};
        var zone=Card(picker,surface,6,12);zone.MinHeight=104;zone.BorderBrush=line;
        body.Children.Add(zone);
        var foot=new DockPanel{Margin=new Thickness(0,16,0,0),Height=36};
        var error=Txt("",12);error.Foreground=dark?Hex("#FFB2AC"):Hex("#B33D32");error.Margin=new Thickness(0,0,6,0);
        error.Name="ProjectNotice";error.TextTrimming=TextTrimming.CharacterEllipsis;
        Action<string> problem=msg=>{error.Text=msg;error.ToolTip=msg;};
        Action nameChanged=()=>{placeholder.Visibility=input.Text.Length==0?Visibility.Visible:Visibility.Collapsed;problem("");};
        input.TextChanged+=delegate{nameChanged();};nameChanged();
        var card=Card(body,surface,16,16);card.MaxWidth=512;card.BorderThickness=new Thickness(0);
        card.Margin=new Thickness(12);card.VerticalAlignment=VerticalAlignment.Center;
        card.Effect=new DropShadowEffect{Color=Colors.Black,Opacity=.23,BlurRadius=22,ShadowDepth=5,Direction=270};
        var mask=new Border{Background=Hex("#88000000"),Child=new ScrollViewer{Content=card,VerticalContentAlignment=VerticalAlignment.Center,
            HorizontalScrollBarVisibility=ScrollBarVisibility.Disabled,VerticalScrollBarVisibility=ScrollBarVisibility.Auto}};
        KeyboardNavigation.SetTabNavigation(mask,KeyboardNavigationMode.Cycle);
        Func<bool> current=()=>epoch==generation&&mask==projectOverlay&&UserData!=null;
        Action<bool> pending=value=>{busy=value;body.IsEnabled=!value;mask.Cursor=value?Cursors.Wait:null;};
        Action draw=null;
        Action<ProjectSource> append=f=>{
            if(folders.Any(v=>String.Equals(v.Root,f.Root,StringComparison.OrdinalIgnoreCase))){problem("这个文件夹已经添加过了。");return;}
            if(folders.Count==0&&String.IsNullOrWhiteSpace(input.Text)){
                var value=f.Name();
                if(value.Length<=90)input.Text=value;
            }
            folders.Add(f);problem("");draw();
        };
        Action pick=async ()=>{
            if(busy||!canPick||!current())return;
            CloseMenu();pending(true);problem("");
            try{
                var result=await ProjectCall(GuidText(),new{kind="pick_source"});
                if(!current())return;
                var f=new ProjectSource{Root=S(result,"root"),Bookmark=S(result,"bookmark")};
                if(f.Root==""||f.Bookmark=="")throw new InvalidOperationException("无法添加该文件夹，请重试。");
                append(f);
            }catch(Exception ex){
                if(current()&&ex.Message!="未选择项目目录。")problem(ex.Message);
            }finally{pending(false);if(current()){input.Focus();input.CaretIndex=input.Text.Length;}}
        };
        draw=()=>{
            picker.Children.Clear();
            if(!canPick){
                var info=Txt(PersonalMode?"个人模式可创建聊天项目。添加本机文件夹需要团队账号。":"未获项目文件权限，仍可按名称创建聊天项目。",12);
                info.Foreground=muted;info.TextAlignment=TextAlignment.Center;picker.Children.Add(info);return;
            }
            if(folders.Count>0){
                var rows=new StackPanel{Margin=new Thickness(4,0,2,0)};
                foreach(var f in folders){
                    bool first=ReferenceEquals(folders[0],f);
                    var row=new DockPanel{Margin=new Thickness(0,1,0,1)};
                    var drop=Tiny("close","移除文件夹",()=>{folders.Remove(f);problem("");draw();},15);drop.ToolTip="从项目移除，不删除磁盘文件";
                    DockIt(row,drop,Dock.Right);
                    var data=new DockPanel();var folderIcon=Symbol("folder",17);folderIcon.Margin=new Thickness(0,0,9,0);
                    DockIt(data,folderIcon,Dock.Left);
                    if(first&&folders.Count>1){
                        var tag=Caption("主目录",11.5,muted);tag.Margin=new Thickness(6,0,0,0);DockIt(data,tag,Dock.Right);
                    }
                    var path=new StackPanel();path.Children.Add(Caption(f.Name(),13,ink,true));path.Children.Add(Caption(f.Root,11.5,muted));data.Children.Add(path);
                    var primary=Quiet("设为主目录 "+f.Name(),()=>{folders.Remove(f);folders.Insert(0,f);draw();},data);
                    primary.HorizontalContentAlignment=HorizontalAlignment.Stretch;
                    primary.ToolTip=first?f.Root:"点击设为主目录\n"+f.Root;
                    row.Children.Add(primary);rows.Children.Add(row);
                }
                picker.Children.Add(new ScrollViewer{Content=rows,MaxHeight=147,Margin=new Thickness(0,0,0,6),VerticalScrollBarVisibility=ScrollBarVisibility.Auto});
            }else{
                Button target=null;var icon=Symbol("down",14,ink);icon.Margin=new Thickness(5,0,0,0);
                target=Quiet("选择文件夹来源",()=>{
                    var menu=MenuStack(238);
                    MenuAction(menu,"folder-add","浏览此电脑…",pick);
                    var previous=(history.Sources??new List<ProjectSource>()).Where(f=>f!=null&&!string.IsNullOrEmpty(f.Root)&&!string.IsNullOrEmpty(f.Bookmark))
                        .GroupBy(f=>f.Root,StringComparer.OrdinalIgnoreCase).Select(g=>g.Last()).Reverse().Take(4).ToList();
                    if(previous.Count>0){
                        Divider(menu);
                        foreach(var f in previous){
                            var recent=ItemButton("folder",f.Name()+"  ·  "+f.Project,()=>{CloseMenu();append(f);});
                            recent.ToolTip=f.Root;menu.Children.Add(recent);
                        }
                    }
                    Flyout(target,menu);
                },Row(Caption("在此电脑上添加文件夹",13,muted,true),icon));
                target.HorizontalAlignment=HorizontalAlignment.Center;target.Margin=new Thickness(0,0,0,6);
                picker.Children.Add(target);
            }
            var add=ProjectPill("添加",pick,false);add.Name="AddSource";add.HorizontalAlignment=HorizontalAlignment.Center;
            picker.Children.Add(add);
        };
        draw();
        Action save=async ()=>{
            if(!current()||busy)return;
            string name=input.Text.Trim();string issue=ProjectProblem(name,original);
            if(issue!=""){input.Focus();problem(issue);return;}
            bool bind=!edit&&folders.Count>0;
            pending(true);problem("");
            try{
                if(bind){
                    await UseSource(folders[0]);
                    if(!current())return;
                }
                StoreProject(original,name,folders);
                if(!edit){
                    if(!bind)ResetWorkspace();
                    project=name;activeChat=null;mode="ask";
                    searchText="";searchOpen=false;showRecent=true;
                }else if(project==original){
                    project=name;
                    if(wasLinked&&!folders.Any(f=>String.Equals(f.Root,workspaceRoot,StringComparison.OrdinalIgnoreCase)))ResetWorkspace();
                }
                showProjects=true;railHidden=false;close(true);
            }catch(Exception ex){
                if(!current())return;
                if(bind){if(workspaceRoot!="")ResetWorkspace();rebuild=true;}
                problem(ex.Message);
            }finally{pending(false);}
        };
        var submit=ProjectPill(edit?"保存更改":"创建项目",save,true);submit.Name="SaveProject";
        DockIt(foot,submit,Dock.Right);foot.Children.Add(error);body.Children.Add(foot);
        input.KeyDown+=(s,e)=>{if(e.Key==Key.Enter&&!e.Handled){e.Handled=true;save();}};
        mask.PreviewKeyDown+=(s,e)=>{if(e.Key==Key.Escape){e.Handled=true;cancel();}};
        mask.Loaded+=delegate{input.Focus();input.CaretIndex=input.Text.Length;};
        return mask;
    }
}
}
